//! Authority: the one place that decides whether an actor may take an act (ADR 46).
//!
//! There are two principals. The Developer may take every act. Autopilot, its own actor, may take
//! five acts on the Stories of an Epic that holds a live grant, and no other. A grant is written when
//! the Developer accepts an Epic and closed by Withdraw; a withdrawn grant covers nothing new.
//!
//! Every event an Autopilot act writes carries the grant's id (`grant_id` in its payload), so each
//! unattended act traces back to the Developer's one decision.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::domain::check::{check_for_criterion, current_result, CheckResult};
use crate::domain::story::StoryState;
use crate::domain::{now, record_event, EventScope};
use crate::ids::new_id;

/// The id of the `actors` row Autopilot acts as (migration `0023_grants.sql`).
pub const AUTOPILOT_ACTOR_ID: &str = "01M21VR17F2SKYJMVH3P3DFJBW";

/// What an actor may be refused or allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Start,
    Resume,
    AcceptCriterion,
    RequestChanges,
    /// In review back to Running, for a correction.
    TakeCorrection,
    Merge,
    MakeReady,
    Drop,
    CloseStage,
    ConfirmExitTest,
    DecideProposal,
    /// Writing or withdrawing a grant.
    Grant,
    /// Any other act of the Developer's: editing the board's substance or settings by hand, answering
    /// a Round, withdrawing an acceptance, re-running Checks, noting a session.
    Shape,
}

impl Act {
    pub const ALL: [Act; 13] = [
        Act::Start,
        Act::Resume,
        Act::AcceptCriterion,
        Act::RequestChanges,
        Act::TakeCorrection,
        Act::Merge,
        Act::MakeReady,
        Act::Drop,
        Act::CloseStage,
        Act::ConfirmExitTest,
        Act::DecideProposal,
        Act::Grant,
        Act::Shape,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Act::Start => "Start",
            Act::Resume => "Resume",
            Act::AcceptCriterion => "Accept criterion",
            Act::RequestChanges => "Request changes",
            Act::TakeCorrection => "Take correction",
            Act::Merge => "Merge",
            Act::MakeReady => "Make Ready",
            Act::Drop => "Drop",
            Act::CloseStage => "Close Stage",
            Act::ConfirmExitTest => "Confirm exit test",
            Act::DecideProposal => "Decide Proposal",
            Act::Grant => "Grant",
            Act::Shape => "Shape",
        }
    }

    /// Whether a live grant covers the act for the Stories of its Epic.
    pub fn is_grantable(self) -> bool {
        matches!(
            self,
            Act::Start | Act::Resume | Act::AcceptCriterion | Act::TakeCorrection | Act::Merge
        )
    }
}

/// The record an act touches. Authority reads the Epic, the Story and the Check from it.
#[derive(Debug, Clone, Copy)]
pub enum Record<'a> {
    None,
    Story(&'a str),
    Epic(&'a str),
    Criterion(&'a str),
    Stage(&'a str),
    Round(&'a str),
    Proposal(&'a str),
}

/// Who asks. Any actor but the Developer and Autopilot is no principal and is refused every act.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    Developer,
    Autopilot,
    /// An agent, the system actor, or an id that names no actor (`kind` is `None`).
    Other {
        actor_id: String,
        kind: Option<String>,
    },
}

impl Principal {
    /// Resolve the principal of `actor_id` from the `actors` table, so a caller cannot claim a role.
    pub fn of(conn: &Connection, actor_id: &str) -> anyhow::Result<Principal> {
        let kind: Option<String> = conn
            .query_row(
                "SELECT type FROM actors WHERE id = ?1",
                params![actor_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(match kind.as_deref() {
            Some("human") => Principal::Developer,
            Some("system") if actor_id == AUTOPILOT_ACTOR_ID => Principal::Autopilot,
            _ => Principal::Other {
                actor_id: actor_id.to_string(),
                kind,
            },
        })
    }
}

/// Why an act was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The answer of [`may`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// `grant_id` is the grant an Autopilot act rests on; the Developer's act has none.
    Allowed {
        grant_id: Option<String>,
    },
    Refused(Refusal),
}

/// Whether `principal` may take `act` on `record`.
pub fn may(conn: &Connection, principal: &Principal, act: Act, record: Record) -> Verdict {
    match principal {
        Principal::Developer => Verdict::Allowed { grant_id: None },
        Principal::Other { actor_id, kind } => Verdict::Refused(Refusal(match kind {
            Some(kind) => format!(
                "authority refused: actor {actor_id:?} is a {kind:?} actor, and only a human may do this"
            ),
            None => format!("authority refused: actor {actor_id:?} not found"),
        })),
        Principal::Autopilot => match autopilot_may(conn, act, record) {
            Ok(grant_id) => Verdict::Allowed { grant_id },
            Err(reason) => Verdict::Refused(Refusal(format!(
                "authority refused: Autopilot may not {}: {reason}",
                act.as_str()
            ))),
        },
    }
}

/// [`may`] for the actor with id `actor_id`, as an error when refused. Returns the grant id of an
/// Autopilot act. Every writer of an act calls it as its first statement inside its transaction.
pub fn require(
    conn: &Connection,
    actor_id: &str,
    act: Act,
    record: Record,
) -> anyhow::Result<Option<String>> {
    let principal = Principal::of(conn, actor_id)?;
    match may(conn, &principal, act, record) {
        Verdict::Allowed { grant_id } => Ok(grant_id),
        Verdict::Refused(refusal) => anyhow::bail!("{refusal}"),
    }
}

fn autopilot_may(conn: &Connection, act: Act, record: Record) -> Result<Option<String>, String> {
    // Unattended Shaping (ADR 55): no grant exists yet, so these acts rest on the hand-over of the one
    // Epic the open scope names, and on nothing else.
    if matches!(act, Act::Shape | Act::DecideProposal | Act::CloseStage) {
        let target = epic_of_record(conn, record).map_err(|e| format!("{e:#}"))?;
        return crate::domain::unattended_shaping::scope_allows(conn, target.as_deref());
    }
    if !act.is_grantable() {
        return Err("a grant never covers it".to_string());
    }
    let (epic_id, story_id) = scope_of(conn, record).map_err(|e| format!("{e:#}"))?;
    let grant = live_grant(conn, &epic_id)
        .map_err(|e| format!("{e:#}"))?
        .ok_or_else(|| "the Epic holds no live grant".to_string())?;
    match act {
        Act::AcceptCriterion => {
            let Record::Criterion(criterion_id) = record else {
                return Err("it needs the criterion".to_string());
            };
            let story_id = story_id.ok_or("the criterion has no Story")?;
            passes_in_run_of_record(conn, &story_id, criterion_id)?;
        }
        Act::Merge => {
            let story_id = story_id.ok_or("it needs the Story")?;
            let prepare_only: bool = conn
                .query_row(
                    "SELECT prepare_only FROM stories WHERE id = ?1",
                    params![story_id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if prepare_only {
                return Err("the Story is prepare-only".to_string());
            }
        }
        _ => {
            if story_id.is_none() {
                return Err("it needs the Story".to_string());
            }
        }
    }
    Ok(Some(grant.id))
}

/// The criterion has a Check, and the Check's run of record passed and is not stale.
fn passes_in_run_of_record(
    conn: &Connection,
    story_id: &str,
    criterion_id: &str,
) -> Result<(), String> {
    let check = check_for_criterion(conn, criterion_id)
        .map_err(|e| format!("{e:#}"))?
        .ok_or("the criterion has no Check")?;
    let result = current_result(conn, &check.id).map_err(|e| format!("{e:#}"))?;
    // The head the Story's latest review was opened at: a database read, so no git runs under the
    // board lock.
    let head: Option<String> = conn
        .query_row(
            "SELECT head_sha FROM reviews WHERE story_id = ?1 ORDER BY opened_at DESC, id DESC LIMIT 1",
            params![story_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if result.result != CheckResult::Passed || result.is_stale(head.as_deref()) {
        return Err("the Check has no passing run of record".to_string());
    }
    Ok(())
}

/// The Epic `record` sits in, or `None` for a record that names nothing or sits in no Epic.
fn epic_of_record(conn: &Connection, record: Record) -> anyhow::Result<Option<String>> {
    let (sql, id) = match record {
        Record::None => return Ok(None),
        Record::Epic(id) => return Ok(Some(id.to_string())),
        Record::Story(id) => ("SELECT epic_id FROM stories WHERE id = ?1", id),
        Record::Criterion(id) => (
            "SELECT s.epic_id FROM acceptance_criteria c JOIN stories s ON s.id = c.story_id WHERE c.id = ?1",
            id,
        ),
        Record::Stage(id) => ("SELECT epic_id FROM stages WHERE id = ?1", id),
        Record::Round(id) => (
            "SELECT s.epic_id FROM rounds r JOIN stages s ON s.id = r.stage_id WHERE r.id = ?1",
            id,
        ),
        Record::Proposal(id) => ("SELECT epic_id FROM proposals WHERE id = ?1", id),
    };
    Ok(conn
        .query_row(sql, params![id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

/// The Epic, and the Story when the record is one, that `record` sits in.
fn scope_of(conn: &Connection, record: Record) -> anyhow::Result<(String, Option<String>)> {
    match record {
        Record::None => anyhow::bail!("it names no record"),
        Record::Epic(epic_id) => Ok((epic_id.to_string(), None)),
        Record::Stage(_) | Record::Round(_) | Record::Proposal(_) => {
            let epic_id = epic_of_record(conn, record)?.context("the record sits in no Epic")?;
            Ok((epic_id, None))
        }
        Record::Story(story_id) => {
            let epic_id: String = conn
                .query_row(
                    "SELECT epic_id FROM stories WHERE id = ?1",
                    params![story_id],
                    |r| r.get(0),
                )
                .with_context(|| format!("Story {story_id:?} not found"))?;
            Ok((epic_id, Some(story_id.to_string())))
        }
        Record::Criterion(criterion_id) => {
            let (epic_id, story_id): (String, String) = conn
                .query_row(
                    "SELECT s.epic_id, s.id FROM acceptance_criteria c JOIN stories s ON s.id = c.story_id
                     WHERE c.id = ?1",
                    params![criterion_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .with_context(|| format!("criterion {criterion_id:?} not found"))?;
            Ok((epic_id, Some(story_id)))
        }
    }
}

/// The Story move `from → to` as an act, or `None` for a move that is no one's act: the session's
/// hand-off, and the two exits from Landing, which the forge decides.
pub fn act_of_move(from: StoryState, to: StoryState) -> Option<Act> {
    use StoryState::*;
    match (from, to) {
        (Running, InReview) => None,
        (Landing, Merged) | (Landing, InReview) => None,
        (_, Dropped) => Some(Act::Drop),
        (Shaping, Ready) => Some(Act::MakeReady),
        (Ready, Running) => Some(Act::Start),
        (InReview, Running) => Some(Act::TakeCorrection),
        (InReview, Merged) | (InReview, Landing) => Some(Act::Merge),
        _ => Some(Act::Shape),
    }
}

/// A command may not move a Story to a state whose own command does more than write the state.
/// Returns the command to use instead.
pub fn bare_move_refusal(to: StoryState) -> Option<&'static str> {
    match to {
        StoryState::Dropped => Some("drop a Story with story_drop, which also removes its worktree and branch"),
        StoryState::Merged => Some("merge a Story with story_merge, which writes the merge commit on its base branch"),
        StoryState::Ready => Some("make a Story Ready with story_make_ready, which needs a criterion and its Epic's shaping closed"),
        StoryState::Running => Some("start a Story with story_start, or send it back with story_request_changes; both launch its session"),
        _ => None,
    }
}

/// A `grants` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub project_id: String,
    pub epic_id: String,
    pub granted_by: String,
    pub granted_at: String,
    pub withdrawn_at: Option<String>,
}

const GRANT_COLUMNS: &str = "id, project_id, epic_id, granted_by, granted_at, withdrawn_at";

fn row_to_grant(row: &rusqlite::Row) -> rusqlite::Result<Grant> {
    Ok(Grant {
        id: row.get(0)?,
        project_id: row.get(1)?,
        epic_id: row.get(2)?,
        granted_by: row.get(3)?,
        granted_at: row.get(4)?,
        withdrawn_at: row.get(5)?,
    })
}

/// The Epic's live (not withdrawn) grant.
pub fn live_grant(conn: &Connection, epic_id: &str) -> anyhow::Result<Option<Grant>> {
    conn.query_row(
        &format!("SELECT {GRANT_COLUMNS} FROM grants WHERE epic_id = ?1 AND withdrawn_at IS NULL"),
        params![epic_id],
        row_to_grant,
    )
    .optional()
    .context("failed to read the Epic's grant")
}

/// Write the grant that comes with the Developer's acceptance of `epic_id`. Developer only. An Epic
/// that already holds a live grant keeps it and writes nothing.
pub fn grant_epic(conn: &mut Connection, actor_id: &str, epic_id: &str) -> anyhow::Result<Grant> {
    let tx = conn.transaction()?;
    let grant = grant_epic_in_tx(&tx, actor_id, epic_id)?;
    tx.commit().context("failed to commit grant_epic")?;
    Ok(grant)
}

/// [`grant_epic`] inside the caller's transaction, for the write that accepts the Epic.
pub fn grant_epic_in_tx(tx: &Transaction, actor_id: &str, epic_id: &str) -> anyhow::Result<Grant> {
    require(tx, actor_id, Act::Grant, Record::Epic(epic_id))?;
    let (project_id, state): (String, String) = tx
        .query_row(
            "SELECT project_id, state FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    anyhow::ensure!(
        state != "done" && state != "dropped",
        "a {state} Epic takes no grant"
    );
    if let Some(live) = live_grant(tx, epic_id)? {
        return Ok(live);
    }
    let id = new_id();
    let at = now();
    tx.execute(
        "INSERT INTO grants (id, project_id, epic_id, granted_by, granted_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, project_id, epic_id, actor_id, at],
    )
    .context("failed to write the grant")?;
    record_event(
        tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.autopilot_granted",
        &serde_json::json!({ "grant_id": id, "label": "Accepted the Epic for Autopilot" }),
        &at,
    )?;
    Ok(Grant {
        id,
        project_id,
        epic_id: epic_id.to_string(),
        granted_by: actor_id.to_string(),
        granted_at: at,
        withdrawn_at: None,
    })
}

/// Withdraw the Epic's live grant. Developer only. Work already running finishes; Authority refuses
/// every new Autopilot act on the Epic's Stories.
pub fn withdraw_grant(
    conn: &mut Connection,
    actor_id: &str,
    epic_id: &str,
) -> anyhow::Result<Grant> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Grant, Record::Epic(epic_id))?;
    let mut grant = live_grant(&tx, epic_id)?
        .with_context(|| format!("Epic {epic_id:?} holds no live grant"))?;
    let at = now();
    tx.execute(
        "UPDATE grants SET withdrawn_by = ?1, withdrawn_at = ?2 WHERE id = ?3",
        params![actor_id, at, grant.id],
    )
    .context("failed to withdraw the grant")?;
    record_event(
        &tx,
        &grant.project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.autopilot_withdrawn",
        &serde_json::json!({ "grant_id": grant.id, "label": "Withdrew Autopilot's grant" }),
        &at,
    )?;
    tx.commit().context("failed to commit withdraw_grant")?;
    grant.withdrawn_at = Some(at);
    Ok(grant)
}

/// The grant id an event of Autopilot on `epic_id` carries: the live grant, or the latest one when it
/// was withdrawn while the act ran.
pub(crate) fn grant_id_for_event(conn: &Connection, epic_id: &str) -> Option<String> {
    conn.query_row(
        "SELECT id FROM grants WHERE epic_id = ?1 ORDER BY (withdrawn_at IS NULL) DESC, granted_at DESC, id DESC LIMIT 1",
        params![epic_id],
        |r| r.get(0),
    )
    .optional()
    .ok()
    .flatten()
}
