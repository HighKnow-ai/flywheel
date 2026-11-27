//! Intake Proposals (issue #2118): an issue opened on the forge by someone other than Flywheel is
//! filed in Triage as a Proposal to create a Story, under "From GitHub", and nothing changes until
//! the developer decides.
//!
//! The Proposal is a New Story whose payload carries `"source": "github"` and an `intake` object: the
//! issue's number, author and link, whether the author is outside, and the pre-triage note. Accepting
//! it with an amended payload that names the Epic (`epic_id`) and carries the developer's words adopts
//! the issue: the Story is created in Shaping in that Epic and keeps the issue's number, so the forge
//! gets no new issue. Rejecting it is the ordinary
//! rejection; the mirror then closes the issue as not planned with the developer's reason.
//!
//! Text from an outside author, anyone but the developer and the project's own automation, never
//! reaches the board as written. The Proposal holds the issue's link and its title for the card, and no
//! body. The Story's text is what the developer writes when accepting, and an acceptance without a
//! rewrite is refused.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::domain::issue_mirror::MirrorSettings;
use crate::domain::proposal::Proposal;
use crate::domain::proposal_apply::{MAX_STORY_DESCRIPTION_LEN, MAX_STORY_TITLE_LEN};

/// What a Proposal says about the issue it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Intake {
    pub number: u64,
    pub author: String,
    pub url: String,
    /// The author is neither the developer nor the project's own automation.
    pub outside: bool,
    /// The issue's title, for the card. Never the Story's title when the author is outside.
    pub issue_title: String,
}

impl Intake {
    pub fn of(payload: &Value) -> Option<Self> {
        let intake = payload.get("intake")?;
        Some(Self {
            number: intake.get("number")?.as_u64()?,
            author: intake.get("author")?.as_str()?.to_string(),
            url: intake.get("url")?.as_str()?.to_string(),
            outside: intake.get("outside")?.as_bool()?,
            issue_title: intake.get("issue_title")?.as_str()?.to_string(),
        })
    }
}

/// Whether `author` is the developer or one of the project's own automation logins.
pub fn is_trusted_author(settings: &MirrorSettings, author: &str) -> bool {
    let same = |login: &str| login.eq_ignore_ascii_case(author);
    !author.is_empty()
        && (settings.forge_login.as_deref().is_some_and(same)
            || settings.automation_logins.iter().any(|l| same(l)))
}

fn clipped(text: &str, max: usize) -> String {
    text.trim().chars().take(max).collect()
}

/// The payload of an Intake Proposal. The pre-triage note keeps its shape and is empty until a shaping
/// session fills it.
pub fn intake_payload(
    number: u64,
    author: &str,
    url: &str,
    issue_title: &str,
    body: &str,
    trusted: bool,
) -> Value {
    let (title, description) = if trusted {
        (
            clipped(issue_title, MAX_STORY_TITLE_LEN),
            clipped(body, MAX_STORY_DESCRIPTION_LEN),
        )
    } else {
        (format!("GitHub issue #{number}"), String::new())
    };
    json!({
        "source": "github",
        "title": title,
        "description": description,
        "intake": {
            "number": number,
            "author": author,
            "url": url,
            "outside": !trusted,
            "issue_title": clipped(issue_title, MAX_STORY_TITLE_LEN),
            "note": { "epic": null, "kind": null, "criterion": null, "risk_lane": null },
        },
    })
}

/// Whether the project already holds a Proposal for issue `number`, decided or not.
pub(crate) fn already_filed(
    conn: &Connection,
    project_id: &str,
    number: u64,
) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM proposals WHERE project_id = ?1 \
         AND json_extract(payload, '$.intake.number') = ?2)",
        params![project_id, number as i64],
        |r| r.get(0),
    )?)
}

/// Make `number` the issue of Story `story_id`, as the mirror's own state: the next write is an edit,
/// never a create.
pub(crate) fn adopt_in_tx(
    tx: &Transaction,
    project_id: &str,
    story_id: &str,
    number: u64,
) -> anyhow::Result<()> {
    tx.execute(
        "UPDATE stories SET issue_number = ?1 WHERE id = ?2",
        params![number as i64, story_id],
    )
    .context("failed to give the Story the issue's number")?;
    tx.execute(
        "INSERT OR REPLACE INTO mirror_synced (record_id, record_kind, project_id, content, label) \
         VALUES (?1, 'story', ?2, '', '')",
        params![story_id, project_id],
    )?;
    Ok(())
}

/// Settle what an accepted Intake Proposal needs beyond a New Story's own payload, inside the deciding
/// transaction: the Epic the developer chose (`epic_id` in the accepted payload) becomes the Proposal's
/// own, and an outside author's issue needs the developer's description. Does nothing for another kind.
pub(crate) fn place_in_tx(
    tx: &Transaction,
    proposal: &mut Proposal,
    accepted: &Value,
) -> anyhow::Result<()> {
    let Some(intake) = Intake::of(&proposal.payload) else {
        return Ok(());
    };
    let text = |key: &str| {
        accepted
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    anyhow::ensure!(
        !intake.outside || !text("description").is_empty(),
        "The issue's author is outside the project: write the description in your own words"
    );
    let epic_id = text("epic_id");
    anyhow::ensure!(!epic_id.is_empty(), "Choose the Epic this issue goes into");
    let epic_project: Option<String> = tx
        .query_row(
            "SELECT project_id FROM epics WHERE id = ?1",
            params![epic_id],
            |r| r.get(0),
        )
        .optional()?;
    anyhow::ensure!(
        epic_project.as_deref() == Some(proposal.project_id.as_str()),
        "Epic {epic_id:?} is not in this project"
    );
    tx.execute(
        "UPDATE proposals SET epic_id = ?1 WHERE id = ?2",
        params![epic_id, proposal.id],
    )?;
    proposal.epic_id = Some(epic_id.to_string());
    Ok(())
}
