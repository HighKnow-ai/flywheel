//! The Issue mirror's intake (issue #2118): what the poll does with an issue Flywheel did not create.
//!
//! The issue becomes an Intake Proposal ([`crate::domain::intake`]) once, however often it changes. One
//! kind skips Triage: an issue titled "<branch> is red", opened by the project's own automation, is
//! the gate saying the trunk is broken. It becomes a Ready Story "Fix red main" in the Epic "Upkeep",
//! with the gate's text as its description. Nothing here starts that Story.
//!
//! A rejected Intake Proposal owes the forge a comment with the developer's reason and a close as not
//! planned. [`settle_rejections`] makes them, one flag per write, so a failed close is tried again
//! without a second comment.

use rusqlite::{params, Connection};
use serde_json::json;

use crate::domain::acceptance_criterion::create_criterion_in_tx;
use crate::domain::actor::system_actor;
use crate::domain::epic::{create_epic_in_tx, EpicSpec};
use crate::domain::intake::{adopt_in_tx, already_filed, intake_payload, is_trusted_author};
use crate::domain::issue_adoption::{adoption_decided, not_adopted_reason};
use crate::domain::issue_mirror::{MirrorPacing, MirrorSettings, Pacer};
use crate::domain::milestone::{create_milestone_in_tx, current_milestone};
use crate::domain::now;
use crate::domain::proposal::{file_proposal_in_tx, NewProposal, ProposalTarget, ProposalVerb};
use crate::domain::story::create_ready_story_by_system_in_tx;
use crate::issue_forge::{CloseReason, IssueForge, IssueView, MirrorTarget};

pub const UPKEEP_EPIC: &str = "Upkeep";
pub const RED_MAIN_STORY: &str = "Fix red main";
/// The standing rule the creation event records.
pub const RED_MAIN_RULE: &str = "main is red skips Triage, owner decision";

/// The branch an issue titled "<branch> is red" names.
fn red_branch(title: &str) -> Option<&str> {
    let branch = title.trim().strip_suffix(" is red")?;
    (!branch.is_empty() && !branch.contains(char::is_whitespace)).then_some(branch)
}

pub(crate) fn issue_url(target: &MirrorTarget, number: u64) -> String {
    format!("https://github.com/{}/issues/{number}", target.repo)
}

/// Handle one issue no record stands for. `Ok(true)` when the board changed.
pub(crate) fn take_in(
    conn: &Connection,
    project_id: &str,
    target: &MirrorTarget,
    settings: &MirrorSettings,
    issue: &IssueView,
) -> anyhow::Result<bool> {
    if issue.closed
        || issue.body.contains("<!-- flywheel:")
        || already_filed(conn, project_id, issue.number)?
        || not_adopted_reason(&issue.labels).is_some()
        || adoption_decided(conn, project_id, issue.number)?
    {
        return Ok(false);
    }
    let url = issue_url(target, issue.number);
    let automation = settings
        .automation_logins
        .iter()
        .any(|l| l.eq_ignore_ascii_case(&issue.author));
    if automation && red_branch(&issue.title).is_some() {
        fix_red_main(conn, project_id, issue, &url)?;
        return Ok(true);
    }
    file_intake(
        conn,
        project_id,
        &url,
        settings,
        issue,
        &format!(
            "{} opened GitHub issue #{} and no one has triaged it.",
            issue.author, issue.number
        ),
        false,
    )?;
    Ok(true)
}

/// File the Intake Proposal of `issue`. `epic_shaped` marks an outside issue that reads as an Epic of
/// Stories: the card says so and the text stays out.
pub(crate) fn file_intake(
    conn: &Connection,
    project_id: &str,
    url: &str,
    settings: &MirrorSettings,
    issue: &IssueView,
    rationale: &str,
    epic_shaped: bool,
) -> anyhow::Result<()> {
    let trusted = is_trusted_author(settings, &issue.author);
    let mut payload = intake_payload(
        issue.number,
        &issue.author,
        url,
        &issue.title,
        &issue.body,
        trusted,
    );
    if epic_shaped {
        payload["intake"]["epic_shaped"] = json!(true);
    }
    let actor = system_actor(conn)?.id;
    let tx = conn.unchecked_transaction()?;
    file_proposal_in_tx(
        &tx,
        &actor,
        &NewProposal {
            project_id,
            session_id: None,
            epic_id: None,
            verb: ProposalVerb::Create,
            target: ProposalTarget::Story,
            target_id: None,
            payload,
            rationale: Some(rationale),
        },
        &now(),
    )?;
    tx.commit()?;
    Ok(())
}

/// The Ready Story "Fix red main" for a gate's issue. The Epic "Upkeep" is made when the project has
/// none. The system, not the developer, creates the Story in Ready, under the owner's standing rule
/// "main is red skips Triage"; the Epic stays as it was made.
fn fix_red_main(
    conn: &Connection,
    project_id: &str,
    issue: &IssueView,
    url: &str,
) -> anyhow::Result<()> {
    let actor = system_actor(conn)?.id;
    let tx = conn.unchecked_transaction()?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM epics WHERE project_id = ?1 AND title = ?2 AND state NOT IN ('done', 'dropped') \
             ORDER BY rank, id LIMIT 1",
            params![project_id, UPKEEP_EPIC],
            |r| r.get(0),
        )
        .ok();
    let epic_id = match existing {
        Some(id) => id,
        None => {
            let milestone = match current_milestone(&tx, project_id)? {
                Some(m) => m.id,
                None => {
                    create_milestone_in_tx(&tx, project_id, &actor, UPKEEP_EPIC, None, json!({}))?
                        .id
                }
            };
            let epic = create_epic_in_tx(
                &tx,
                &actor,
                &milestone,
                UPKEEP_EPIC,
                &EpicSpec::default(),
                json!({}),
            )?;
            epic.id
        }
    };
    let evidence = issue.body.trim();
    let description = format!("{evidence}\n\nThe gate's issue: {url}");
    let story = create_ready_story_by_system_in_tx(
        &tx,
        &actor,
        &epic_id,
        RED_MAIN_STORY,
        Some(description.trim()),
        RED_MAIN_RULE,
    )?;
    create_criterion_in_tx(&tx, &actor, &story.id, "The gate passes on main again")?;
    adopt_in_tx(&tx, project_id, &story.id, issue.number)?;
    tx.commit()?;
    Ok(())
}

/// Comment on and close the issue of every rejected Intake Proposal that still owes the forge.
pub(crate) fn settle_rejections(
    conn: &Connection,
    forge: &dyn IssueForge,
    pacer: &mut Pacer,
    pacing: MirrorPacing,
    project_id: &str,
    target: &MirrorTarget,
) -> anyhow::Result<()> {
    let owed = conn
        .prepare(
            "SELECT id, json_extract(payload, '$.intake.number'), rejection_reason, \
                    json_extract(payload, '$.intake.commented') IS NOT NULL \
             FROM proposals WHERE project_id = ?1 AND state = 'rejected' \
               AND json_extract(payload, '$.intake.number') IS NOT NULL \
               AND json_extract(payload, '$.intake.closed') IS NULL ORDER BY created_at, id",
        )?
        .query_map(params![project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mark = |id: &str, key: &str| {
        conn.execute(
            &format!("UPDATE proposals SET payload = json_set(payload, '$.intake.{key}', json('true')) WHERE id = ?1"),
            params![id],
        )
    };
    for (id, number, reason, commented) in owed {
        if pacer.made + 2 > pacing.max_writes {
            return Ok(());
        }
        let number = number as u64;
        if !commented {
            let note = match reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                Some(reason) => {
                    format!("Flywheel's developer is not taking this issue on. Reason: {reason}")
                }
                None => "Flywheel's developer is not taking this issue on.".to_string(),
            };
            pacer.paced(|| forge.comment(target, number, &note))?;
            mark(&id, "commented")?;
        }
        pacer.paced(|| forge.close_issue(target, number, CloseReason::NotPlanned))?;
        mark(&id, "closed")?;
    }
    Ok(())
}
