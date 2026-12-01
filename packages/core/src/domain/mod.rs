//! Domain mutation and read functions — the only code in this workspace that executes a
//! mutating SQL statement (ARCHITECTURE.md §3, D-03). The renderer and the sidecar reach the
//! database only through the Rust command surface in `packages/desktop`, which calls straight
//! through to these functions — never by opening the SQLite file itself.
//!
//! The record domain follows `GLOSSARY.md` exactly (ADR 0003): a project's Roadmap is its
//! [`milestone`]s in rank order; each [`epic`] sits in one Milestone; each [`story`] sits in one
//! Epic and carries its [`acceptance_criterion`]s (each with an optional [`check`]) and its
//! [`task`] checklist. Agents write to the board only through [`proposal`]s. ADRs live in the
//! managed repo and the board keeps an [`adr_link`] to them. A Story's agent sessions are
//! [`session`]s (the `sessions` table), each leaving a [`session_summary`].

use anyhow::Context;
use rusqlite::{params, Transaction};

use crate::domain::event::{append_event, next_sequence};

pub mod acceptance_criterion;
pub mod actor;
pub mod adapter_config;
pub mod adr_link;
pub mod authority;
pub mod autopilot_limits;
pub mod autopilot_pause;
pub mod check;
pub mod confirm_done;
pub mod convention;
pub mod convention_adr;
pub mod convention_findings;
pub mod epic;
pub mod epic_proposal;
pub mod event;
pub mod foggy_milestone;
pub mod handoff;
pub mod hook_state;
pub mod hook_wiring;
pub mod intake;
pub mod issue_adoption;
pub mod issue_mirror;
pub mod issue_mirror_intake;
pub mod issue_mirror_notices;
pub mod issue_mirror_poll;
pub mod issue_mirror_refs;
pub mod landing;
pub mod milestone;
pub mod onboarding;
pub mod permission_request;
pub mod permission_rule;
pub mod project;
pub mod proposal;
pub mod proposal_apply;
pub mod question;
pub mod quick_story;
pub mod rate_limit;
pub mod readiness;
pub mod request_changes;
pub mod retro;
pub mod review;
pub mod review_decisions;
pub mod roadmap_round;
pub mod round;
pub mod run_ledger;
pub mod session;
pub mod session_ending;
pub mod session_kind;
pub mod session_note;
pub mod session_policy;
pub mod session_summary;
pub mod settings;
pub mod shape_check;
pub mod shaping_tool;
pub mod stage;
pub mod story;
pub mod story_blockers;
pub mod story_drop;
pub mod story_lane;
pub mod story_merge;
pub mod story_proposal_tool;
pub mod story_spend;
pub mod task;
pub mod task_tool;
pub mod unattended_shaping;
pub mod worktree;

/// Where an event belongs, so a record's timeline is one indexed read: the Story and Epic it
/// concerns, denormalised onto the row at write time.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct EventScope<'a> {
    pub story_id: Option<&'a str>,
    pub epic_id: Option<&'a str>,
}

/// Append one local event inside the caller's transaction: the sequence allocation and the row,
/// in the shape every record writer in this module uses.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_event(
    tx: &Transaction,
    project_id: &str,
    stream_type: &str,
    stream_id: &str,
    scope: EventScope,
    actor_id: &str,
    event_type: &str,
    payload: &serde_json::Value,
    now: &str,
) -> anyhow::Result<String> {
    let sequence = next_sequence(tx, project_id, "local")?;
    let stamped;
    let payload = if actor_id == authority::AUTOPILOT_ACTOR_ID {
        let grant_id = scope
            .epic_id
            .and_then(|epic_id| authority::grant_id_for_event(tx, epic_id));
        stamped = match payload {
            serde_json::Value::Object(fields) => {
                let mut fields = fields.clone();
                fields.insert("grant_id".to_string(), serde_json::json!(grant_id));
                serde_json::Value::Object(fields)
            }
            other => other.clone(),
        };
        &stamped
    } else {
        payload
    };
    append_event(
        tx,
        project_id,
        "local",
        sequence,
        stream_type,
        stream_id,
        scope.story_id,
        scope.epic_id,
        actor_id,
        event_type,
        payload,
        now,
    )
}

/// Allocate the project's next human-readable key (`FLY-12`) inside the caller's transaction, so
/// the key and the row that carries it commit together: no gaps, no races. Epics and Stories share
/// the one counter.
pub(crate) fn allocate_key(tx: &Transaction, project_id: &str) -> anyhow::Result<String> {
    tx.query_row(
        "UPDATE projects SET key_counter = key_counter + 1
         WHERE id = ?1
         RETURNING key_prefix || '-' || key_counter",
        params![project_id],
        |row| row.get(0),
    )
    .with_context(|| format!("failed to allocate the next key for project {project_id:?}"))
}

/// A write transaction that takes the write lock at once, so that `busy_timeout` makes it wait. A
/// deferred transaction that reads first fails with SQLITE_BUSY, with no wait, when another
/// connection commits between its read and its first write.
pub fn write_transaction(conn: &mut rusqlite::Connection) -> rusqlite::Result<Transaction<'_>> {
    conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
}

/// The current time as the RFC 3339 text every timestamp column holds.
pub(crate) fn now() -> String {
    crate::timestamp::now_rfc3339()
}
