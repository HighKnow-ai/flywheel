//! Unattended Shaping (issue #2117, ADR 55): Stages 2 and 3 of an Epic run with no Developer in the
//! loop and end in one Epic Proposal.
//!
//! The Developer hands an Epic over once ([`hand_over`]), after Ideation closed Stage 1. From then on
//! every act is Autopilot's, or the agent's own filing, and never the Developer's:
//!
//! - a two-way question of a Round is answered with its recommendation and kept as an assumption
//!   ([`assumptions_for_epic`]); a question the session marks `one_way`, and an ADR question, waits for
//!   the Developer as a Round, and Shaping holds until it is answered;
//! - a Proposal the session files is decided at once by Autopilot;
//! - [`advance`] closes Stage 2, and submits the Epic Proposal once Stage 3 holds a criterion for every
//!   Story. It never closes Stage 3: Accept does, and it is the Developer's one decision.
//!
//! Authority gives Autopilot no act outside an Epic's grant. The acts above are allowed only inside a
//! [`ShapingScope`], which names one handed-over Epic that has not been proposed.

use std::ops::{Deref, DerefMut};

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::domain::authority::{require, Act, Record, AUTOPILOT_ACTOR_ID};
use crate::domain::proposal::accept_proposal;
use crate::domain::round::{answer_two_way_in_tx, get_round, round_result};
use crate::domain::session::{
    live_shaping_session, start_shaping_session, ShapingSession, ShapingSubject,
};
use crate::domain::shaping_tool::ShapingToolOutcome;
use crate::domain::stage::{close_stage, open_stage, stage_status, OpenItem, StageKind};
use crate::domain::{now, record_event, EventScope};
use crate::ids::new_id;

/// Sessions Autopilot starts in one Stage before it stops and waits for the Developer.
pub const MAX_SESSIONS_PER_STAGE: i64 = 3;

/// A two-way question answered with its recommendation, as the Epic Proposal lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assumption {
    pub question_id: String,
    pub round: i64,
    pub number: i64,
    pub title: String,
    pub question: String,
    pub answer: String,
    pub because: String,
}

/// Every assumption of the Epic, oldest first.
pub fn assumptions_for_epic(conn: &Connection, epic_id: &str) -> anyhow::Result<Vec<Assumption>> {
    let mut stmt = conn.prepare(
        "SELECT q.id, r.number, q.number, q.title, q.question, COALESCE(q.answer, ''), q.because
         FROM shaping_assumptions a
         JOIN round_questions q ON q.id = a.question_id
         JOIN rounds r ON r.id = q.round_id
         WHERE a.epic_id = ?1 ORDER BY a.recorded_at, r.number, q.number",
    )?;
    let rows = stmt
        .query_map(params![epic_id], |r| {
            Ok(Assumption {
                question_id: r.get(0)?,
                round: r.get(1)?,
                number: r.get(2)?,
                title: r.get(3)?,
                question: r.get(4)?,
                answer: r.get(5)?,
                because: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>();
    rows.context("failed to read the Epic's assumptions")
}

/// Whether the Developer handed the Epic's Stages 2 and 3 to Autopilot.
pub fn is_handed_over(conn: &Connection, epic_id: &str) -> anyhow::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT shaping_handed_at IS NOT NULL FROM epics WHERE id = ?1",
            params![epic_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// The Developer hands the Epic's Stages 2 and 3 to Autopilot. A choice of mode, like Pause: it
/// decides nothing of the Epic's content, which stays for the Epic Proposal. Refused unless Ideation
/// closed Stage 1, and once the Epic waits for a decision.
pub fn hand_over(conn: &mut Connection, actor_id: &str, epic_id: &str) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let (project_id, key, state, proposed_at): (String, String, String, Option<String>) = tx
        .query_row(
            "SELECT project_id, key, state, proposed_at FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    anyhow::ensure!(
        state == "shaping" && proposed_at.is_none(),
        "Epic {key} is not in Shaping, or already waits for a decision"
    );
    let stage = open_stage(&tx, &ShapingSubject::Epic(epic_id.to_string()))?;
    anyhow::ensure!(
        stage.is_some_and(|s| s.kind != StageKind::ChallengeSpec),
        "close Stage 1 of Epic {key} first: Ideation decides it, Autopilot shapes Stages 2 and 3"
    );
    let at = now();
    tx.execute(
        "UPDATE epics SET shaping_handed_at = COALESCE(shaping_handed_at, ?1), updated_at = ?1 WHERE id = ?2",
        params![at, epic_id],
    )?;
    record_event(
        &tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.shaping_handed_over",
        &serde_json::json!({ "label": format!("Handed Stages 2 and 3 of Epic {key} to Autopilot") }),
        &at,
    )?;
    tx.commit().context("failed to commit hand_over")?;
    Ok(())
}

/// The Developer takes the Epic back. The next tick starts no session for it. A session already
/// running finishes, and its later calls wait for the Developer, as in attended Shaping.
pub fn withdraw_hand_over(
    conn: &mut Connection,
    actor_id: &str,
    epic_id: &str,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let (project_id, key, handed): (String, String, bool) = tx
        .query_row(
            "SELECT project_id, key, shaping_handed_at IS NOT NULL FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    anyhow::ensure!(handed, "Epic {key} was not handed to Autopilot");
    let at = now();
    tx.execute(
        "UPDATE epics SET shaping_handed_at = NULL, updated_at = ?1 WHERE id = ?2",
        params![at, epic_id],
    )?;
    record_event(
        &tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.shaping_hand_over_withdrawn",
        &serde_json::json!({ "label": format!("Took Epic {key} back from Autopilot") }),
        &at,
    )?;
    tx.commit().context("failed to commit withdraw_hand_over")?;
    Ok(())
}

const SCOPE_TABLE: &str = "temp.unattended_shaping_scope";

/// What Authority reads for Autopilot's acts of unattended Shaping: `Ok(None)` (no grant) while a
/// [`ShapingScope`] names a handed-over Epic that is in Shaping and not proposed, and the act
/// targets a record of that Epic. An act that names no record is the Developer's.
pub(crate) fn scope_allows(
    conn: &Connection,
    target_epic: Option<&str>,
) -> Result<Option<String>, String> {
    let epic_id: Option<String> = conn
        .query_row(&format!("SELECT epic_id FROM {SCOPE_TABLE}"), [], |r| {
            r.get(0)
        })
        .optional()
        .unwrap_or(None);
    let Some(epic_id) = epic_id else {
        return Err(
            "a grant never covers it, and no unattended Shaping is in progress".to_string(),
        );
    };
    if target_epic != Some(epic_id.as_str()) {
        return Err("it is not an act on a record of the Epic handed to Autopilot".to_string());
    }
    let open: bool = conn
        .query_row(
            "SELECT state = 'shaping' AND proposed_at IS NULL AND shaping_handed_at IS NOT NULL FROM epics WHERE id = ?1",
            params![epic_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if open {
        Ok(None)
    } else {
        Err("the Epic is not handed to Autopilot, or already waits for a decision".to_string())
    }
}

/// The span in which Autopilot shapes one Epic. It borrows the connection and clears itself on drop.
pub struct ShapingScope<'c> {
    conn: &'c mut Connection,
}

/// Enter the scope of a handed-over Epic that is in Shaping and not proposed.
pub fn enter<'c>(conn: &'c mut Connection, epic_id: &str) -> anyhow::Result<ShapingScope<'c>> {
    anyhow::ensure!(
        is_handed_over(conn, epic_id)?,
        "Epic {epic_id:?} was not handed to Autopilot"
    );
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS unattended_shaping_scope (epic_id TEXT NOT NULL);
         DELETE FROM {SCOPE_TABLE};"
    ))?;
    conn.execute(
        &format!("INSERT INTO {SCOPE_TABLE} (epic_id) VALUES (?1)"),
        params![epic_id],
    )?;
    Ok(ShapingScope { conn })
}

impl Deref for ShapingScope<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn
    }
}

impl DerefMut for ShapingScope<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn
    }
}

impl Drop for ShapingScope<'_> {
    fn drop(&mut self) {
        let _ = self.conn.execute(&format!("DELETE FROM {SCOPE_TABLE}"), []);
    }
}

/// The Epic a live unattended shaping session works on, or `None` for any other session.
pub fn unattended_epic_of(conn: &Connection, session_id: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT s.epic_id FROM sessions s JOIN epics e ON e.id = s.epic_id
             WHERE s.id = ?1 AND s.kind = 'shaping' AND s.mode = 'unattended'
               AND e.shaping_handed_at IS NOT NULL",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// Start an unattended shaping session on a handed-over Epic, as Autopilot. The caller spawns the
/// agent from the Epic's packet, as it does for an attended session.
pub fn begin_session(conn: &mut Connection, epic_id: &str) -> anyhow::Result<ShapingSession> {
    anyhow::ensure!(
        is_handed_over(conn, epic_id)?,
        "Epic {epic_id:?} was not handed to Autopilot"
    );
    let session = start_shaping_session(
        conn,
        &ShapingSubject::Epic(epic_id.to_string()),
        crate::domain::session_kind::SessionKind::Shaping
            .launch_policy()
            .permission_mode,
        AUTOPILOT_ACTOR_ID,
    )?;
    conn.execute(
        "UPDATE sessions SET mode = 'unattended' WHERE id = ?1",
        params![session.id],
    )?;
    let at = now();
    let tx = conn.transaction()?;
    record_event(
        &tx,
        &session.project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        AUTOPILOT_ACTOR_ID,
        "session.launched_unattended",
        &serde_json::json!({ "session_id": session.id, "label": "Autopilot started unattended Shaping" }),
        &at,
    )?;
    tx.commit().context("failed to commit begin_session")?;
    Ok(session)
}

/// What an unattended session's call leaves behind, once Autopilot has settled it: every two-way
/// question of a posted Round answered (an assumption each), every Proposal filed decided. A Round
/// that keeps a one-way question stays held.
pub fn settle_call(
    conn: &mut Connection,
    session_id: &str,
    outcome: ShapingToolOutcome,
) -> anyhow::Result<ShapingToolOutcome> {
    let Some(epic_id) = unattended_epic_of(conn, session_id)? else {
        return Ok(outcome);
    };
    let mut scope = enter(conn, &epic_id)?;
    match outcome {
        ShapingToolOutcome::Held {
            round_id,
            project_id,
        } => {
            answer_two_way(&mut scope, &epic_id, &round_id)?;
            let round = get_round(&scope, &round_id)?.context("the Round just settled")?;
            if round.state == "answered" {
                Ok(ShapingToolOutcome::Answered {
                    result: round_result(&round),
                    project_id,
                })
            } else {
                Ok(ShapingToolOutcome::Held {
                    round_id,
                    project_id,
                })
            }
        }
        ShapingToolOutcome::Answered {
            mut result,
            project_id,
        } => {
            if let Some(proposal_id) = result.get("proposal_id").and_then(Value::as_str) {
                let proposal_id = proposal_id.to_string();
                accept_proposal(&mut scope, AUTOPILOT_ACTOR_ID, &proposal_id).with_context(
                    || format!("Autopilot could not accept Proposal {proposal_id}"),
                )?;
                result["state"] = Value::from("accepted");
                result["next"] = Value::from(
                    "Autopilot accepted it: it is on the Epic now. Keep going; nobody answers a question for you.",
                );
            }
            Ok(ShapingToolOutcome::Answered { result, project_id })
        }
    }
}

/// Answer the two-way questions of `round_id` with their recommendations, and write one assumption
/// for each, in one transaction.
fn answer_two_way(conn: &mut Connection, epic_id: &str, round_id: &str) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, AUTOPILOT_ACTOR_ID, Act::Shape, Record::Round(round_id))?;
    let at = now();
    let (answered, _) = answer_two_way_in_tx(&tx, AUTOPILOT_ACTOR_ID, round_id, &at)?;
    let project_id: String = tx.query_row(
        "SELECT project_id FROM epics WHERE id = ?1",
        params![epic_id],
        |r| r.get(0),
    )?;
    for question_id in &answered {
        tx.execute(
            "INSERT INTO shaping_assumptions (id, project_id, epic_id, question_id, actor_id, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![new_id(), project_id, epic_id, question_id, AUTOPILOT_ACTOR_ID, at],
        )?;
        record_event(
            &tx,
            &project_id,
            "round_question",
            question_id,
            EventScope {
                story_id: None,
                epic_id: Some(epic_id),
            },
            AUTOPILOT_ACTOR_ID,
            "shaping.assumption_recorded",
            &serde_json::json!({ "label": "Answered a two-way question and recorded it as an assumption" }),
            &at,
        )?;
    }
    tx.commit().context("failed to commit answer_two_way")?;
    Ok(())
}

/// What unattended Shaping does next on an Epic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Close the open Stage (Stage 2 only).
    CloseStage(String),
    /// Stage 3 is complete: hand the Epic to the Developer.
    Submit,
    /// A session must work the open Stage.
    NeedsSession,
    /// Nothing to do now, and why.
    Waiting(String),
}

fn sessions_in_stage(conn: &Connection, epic_id: &str, since: &str) -> anyhow::Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM sessions WHERE kind = 'shaping' AND epic_id = ?1 AND mode = 'unattended' AND started_at >= ?2",
        params![epic_id, since],
        |r| r.get(0),
    )?)
}

fn last_session_completed(
    conn: &Connection,
    epic_id: &str,
    since: &str,
) -> anyhow::Result<Option<bool>> {
    Ok(conn
        .query_row(
            "SELECT status = 'completed' FROM sessions
             WHERE kind = 'shaping' AND epic_id = ?1 AND mode = 'unattended' AND started_at >= ?2
             ORDER BY started_at DESC, id DESC LIMIT 1",
            params![epic_id, since],
            |r| r.get(0),
        )
        .optional()?)
}

/// The Developer sent the Epic Proposal back after the latest session started: it needs a session
/// that reads the note.
fn sent_back_since_last_session(conn: &Connection, epic_id: &str) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT COALESCE((SELECT MAX(occurred_at) FROM events WHERE epic_id = ?1 AND event_type = 'epic.proposal_sent_back'), '')
              >= COALESCE((SELECT MAX(started_at) FROM sessions WHERE kind = 'shaping' AND epic_id = ?1), '')
              AND EXISTS (SELECT 1 FROM events WHERE epic_id = ?1 AND event_type = 'epic.proposal_sent_back')",
        params![epic_id],
        |r| r.get(0),
    )?)
}

/// The next step of the Epic's unattended Shaping. Reads only.
pub fn next_step(conn: &Connection, epic_id: &str) -> anyhow::Result<Step> {
    let (state, handed, proposed): (String, bool, bool) = conn
        .query_row(
            "SELECT state, shaping_handed_at IS NOT NULL, proposed_at IS NOT NULL FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    if state != "shaping" || !handed {
        return Ok(Step::Waiting("the Epic is not handed to Autopilot".into()));
    }
    if proposed {
        return Ok(Step::Waiting(
            "the Epic Proposal waits for the Developer".into(),
        ));
    }
    let subject = ShapingSubject::Epic(epic_id.to_string());
    let Some(stage) = open_stage(conn, &subject)? else {
        return Ok(Step::Waiting("no Stage is open".into()));
    };
    if stage.kind == StageKind::ChallengeSpec {
        return Ok(Step::Waiting("Stage 1 is Ideation's".into()));
    }
    if live_shaping_session(conn, &subject)?.is_some() {
        return Ok(Step::Waiting("a session is working".into()));
    }
    let status = stage_status(conn, &stage.id)?;
    let held = status
        .open_items
        .iter()
        .any(|i| matches!(i, OpenItem::Question { .. } | OpenItem::Proposal { .. }));
    if held {
        return Ok(Step::Waiting(
            "a question or a Proposal waits for the Developer".into(),
        ));
    }
    let sessions = sessions_in_stage(conn, epic_id, &stage.opened_at)?;
    let needs_session = || -> Step {
        if sessions >= MAX_SESSIONS_PER_STAGE {
            Step::Waiting(format!(
                "{sessions} sessions did not finish the {} Stage",
                stage.kind.label()
            ))
        } else {
            Step::NeedsSession
        }
    };
    if !status.open_items.is_empty() {
        return Ok(needs_session());
    }
    if last_session_completed(conn, epic_id, &stage.opened_at)? != Some(true)
        || sent_back_since_last_session(conn, epic_id)?
    {
        return Ok(needs_session());
    }
    if stage.kind == StageKind::Criteria {
        return Ok(Step::Submit);
    }
    let stories: i64 = conn.query_row(
        "SELECT COUNT(*) FROM stories WHERE epic_id = ?1 AND state = 'shaping'",
        params![epic_id],
        |r| r.get(0),
    )?;
    Ok(if stories == 0 {
        needs_session()
    } else {
        Step::CloseStage(stage.id)
    })
}

/// Where [`advance`] stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Advance {
    /// The Epic Proposal is up for the Developer.
    Submitted,
    /// The caller starts a session ([`begin_session`]) and spawns it.
    NeedsSession,
    Waiting(String),
}

/// Take every step that needs no session, as Autopilot, and say where it stopped.
pub fn advance(conn: &mut Connection, epic_id: &str) -> anyhow::Result<Advance> {
    loop {
        match next_step(conn, epic_id)? {
            Step::CloseStage(stage_id) => {
                let mut scope = enter(conn, epic_id)?;
                close_stage(&mut scope, AUTOPILOT_ACTOR_ID, &stage_id)?;
            }
            Step::Submit => {
                let mut scope = enter(conn, epic_id)?;
                crate::domain::epic_proposal::submit_epic_proposal(
                    &mut scope,
                    AUTOPILOT_ACTOR_ID,
                    epic_id,
                )?;
                return Ok(Advance::Submitted);
            }
            Step::NeedsSession => return Ok(Advance::NeedsSession),
            Step::Waiting(why) => return Ok(Advance::Waiting(why)),
        }
    }
}

/// The handed-over Epics that wait for a session, a Stage close or a submit: what the tick reads.
pub fn epics_to_advance(conn: &Connection) -> anyhow::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM epics WHERE shaping_handed_at IS NOT NULL AND state = 'shaping' AND proposed_at IS NULL
         ORDER BY shaping_handed_at, id",
    )?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}
