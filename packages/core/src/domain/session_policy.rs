//! The session policy (ADR 48): the one place that decides what happens to a request a session
//! reports. The answer depends on the session's kind and mode:
//!
//! - **Ask**, attended only: a permission request card, and the session is Waiting on you.
//! - **Deny**: the request is refused. A shaping session never raises requests, so it never asks.
//! - **Park**, unattended only: the session ends, and the Story becomes Parked with the request as
//!   its reason. Nobody is at the keyboard to ask.
//!
//! A standing "always allow" rule of the project (`permission_rule`) allows a plain tool call in
//! either mode, before the card or the park. A Gated action and a question never match a rule, so
//! they still ask or park.
//!
//! The shim, the sidecar and the desktop's handlers report a request and obey the answer. None of
//! them holds a rule of its own.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::domain::permission_rule::{matching_rule, PermissionRule};
use crate::domain::session_kind::SessionKind;
use crate::domain::{now, record_event, EventScope};

/// Who is at the keyboard when a session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The Developer pressed Start or Resume. The agent may raise permission requests.
    Attended,
    /// Autopilot started the session, under a grant.
    Unattended,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Attended, Mode::Unattended];

    /// The `sessions.mode` value.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Attended => "attended",
            Mode::Unattended => "unattended",
        }
    }

    pub fn parse(value: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.as_str() == value)
    }
}

/// What a session reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// A tool call the session's mode does not allow.
    Tool,
    /// The agent's own question (`AskUserQuestion`).
    Question,
    /// A Gated action the shim caught (`destructive.rs`).
    Gated,
}

impl Request {
    pub const ALL: [Request; 3] = [Request::Tool, Request::Question, Request::Gated];
}

/// The policy's answer to a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Ask,
    Deny,
    Park,
}

/// The answer for a `request` reported by a session of `kind` in `mode`.
pub fn decide(kind: SessionKind, mode: Mode, request: Request) -> Answer {
    match (kind, mode, request) {
        (SessionKind::Shaping, _, _) => Answer::Deny,
        (SessionKind::Story, Mode::Attended, _) => Answer::Ask,
        (SessionKind::Story, Mode::Unattended, _) => Answer::Park,
    }
}

/// The request a tool call is: a question, a Gated action (the shim names its category), or a tool.
pub fn request_of(tool_name: &str, destructive_category: Option<&str>) -> Request {
    if destructive_category.is_some() {
        Request::Gated
    } else if crate::domain::question::is_question(tool_name) {
        Request::Question
    } else {
        Request::Tool
    }
}

/// The kind and mode of `session_id`, or `None` for a session this core does not know.
pub fn session_scope(
    conn: &Connection,
    session_id: &str,
) -> anyhow::Result<Option<(SessionKind, Mode)>> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT kind, mode FROM sessions WHERE id = ?1",
            params![session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .context("failed to read the session's kind and mode")?;
    Ok(row.and_then(|(kind, mode)| Some((SessionKind::parse(&kind)?, Mode::parse(&mode)?))))
}

/// The answer for a request reported by `session_id`, or `None` for an unknown session.
pub fn answer_for_session(
    conn: &Connection,
    session_id: &str,
    request: Request,
) -> anyhow::Result<Option<Answer>> {
    Ok(session_scope(conn, session_id)?.map(|(kind, mode)| decide(kind, mode, request)))
}

/// What the core did with a reported request.
#[derive(Debug, Clone, PartialEq)]
pub enum Reported {
    /// A standing rule of the project allows the call, in either mode. The caller records it and
    /// releases the held request with an allow.
    Allowed(PermissionRule),
    /// Attended: the caller raises the permission request card.
    Ask,
    /// Refused. The caller releases the held request with a refusal.
    Deny,
    /// The Story is Parked. The caller releases the held request with a refusal and ends the session.
    Parked(Parked),
    /// The core knows no such session.
    UnknownSession,
}

/// Apply the policy to a request `session_id` reported: the one entry every place that holds a
/// request calls. A Park is written here, so the board learns of it before the session ends.
pub fn report_request(
    conn: &mut Connection,
    session_id: &str,
    tool_name: &str,
    input_payload: Option<&str>,
    destructive_category: Option<&str>,
) -> anyhow::Result<Reported> {
    let request = request_of(tool_name, destructive_category);
    let answer = answer_for_session(conn, session_id, request)?;
    if matches!(answer, Some(Answer::Ask | Answer::Park)) && request == Request::Tool {
        if let Some(rule) = standing_rule(conn, session_id, tool_name, input_payload)? {
            return Ok(Reported::Allowed(rule));
        }
    }
    Ok(match answer {
        None => Reported::UnknownSession,
        Some(Answer::Ask) => Reported::Ask,
        Some(Answer::Deny) => Reported::Deny,
        Some(Answer::Park) => Reported::Parked(park_story(
            conn,
            session_id,
            tool_name,
            input_payload,
            destructive_category,
        )?),
    })
}

/// The project's standing rule that allows this call, if one does (by project, tool and pattern).
fn standing_rule(
    conn: &Connection,
    session_id: &str,
    tool_name: &str,
    input_payload: Option<&str>,
) -> anyhow::Result<Option<PermissionRule>> {
    let project_id: String = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .context("failed to read the session's project")?;
    let input: serde_json::Value = input_payload
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(serde_json::Value::Null);
    matching_rule(conn, &project_id, tool_name, &input)
}

/// The sentence a Parked Story carries: what the agent asked for.
pub fn request_reason(
    tool_name: &str,
    input_payload: Option<&str>,
    destructive_category: Option<&str>,
) -> String {
    let command = input_payload
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|input| {
            input
                .get("command")
                .and_then(|c| c.as_str())
                .map(str::to_owned)
        });
    let subject = match (command, destructive_category) {
        (Some(command), Some(category)) => format!("{tool_name} ({category}): {command}"),
        (Some(command), None) => format!("{tool_name}: {command}"),
        (None, Some(category)) => format!("{tool_name} ({category})"),
        (None, None) => tool_name.to_string(),
    };
    format!("Asked to run {subject}")
}

/// The Story session `session_id` parks: the Story's id and the reason written on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    pub story_id: String,
    pub project_id: String,
    pub reason: String,
}

/// Park the Story of `session_id` with the request as its reason, in one transaction. The Story
/// keeps its state. The caller ends the session and releases the held request.
pub fn park_story(
    conn: &mut Connection,
    session_id: &str,
    tool_name: &str,
    input_payload: Option<&str>,
    destructive_category: Option<&str>,
) -> anyhow::Result<Parked> {
    let reason = request_reason(tool_name, input_payload, destructive_category);
    let tx = conn.transaction()?;
    let (story_id, project_id, _) = crate::domain::session::story_session(&tx, session_id)?;
    write_parked(&tx, &story_id, &project_id, &reason, Some(session_id))?;
    tx.commit().context("failed to commit park_story")?;
    Ok(Parked {
        story_id,
        project_id,
        reason,
    })
}

/// Park `story_id` because Autopilot's launch of it failed, with the launch error as the reason.
/// Autopilot's own record: the plan then skips the Story until the Developer acts. A Story already
/// Parked keeps its first reason. Returns whether this call parked it.
pub fn park_story_for_failed_launch(
    conn: &mut Connection,
    story_id: &str,
    error: &str,
) -> anyhow::Result<bool> {
    let tx = conn.transaction()?;
    if parked_reason(&tx, story_id)?.is_some() {
        return Ok(false);
    }
    let project_id: String = tx.query_row(
        "SELECT project_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    let reason = format!("Autopilot could not start it: {error}");
    write_parked(&tx, story_id, &project_id, &reason, None)?;
    tx.commit()
        .context("failed to commit park_story_for_failed_launch")?;
    Ok(true)
}

/// Park the Story of `session_id` because its spend passed the cap: spending past it is a Gated
/// action, and an unattended session never spends on. A Story already Parked keeps its first reason.
pub(crate) fn park_story_for_spend(
    tx: &Transaction,
    story_id: &str,
    session_id: &str,
    reason: &str,
) -> anyhow::Result<()> {
    if parked_reason(tx, story_id)?.is_some() {
        return Ok(());
    }
    let project_id: String = tx.query_row(
        "SELECT project_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    write_parked(tx, story_id, &project_id, reason, Some(session_id))
}

fn write_parked(
    tx: &Transaction,
    story_id: &str,
    project_id: &str,
    reason: &str,
    session_id: Option<&str>,
) -> anyhow::Result<()> {
    let epic_id: String = tx.query_row(
        "SELECT epic_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    let at = now();
    tx.execute(
        "UPDATE stories SET parked_at = ?1, parked_reason = ?2, updated_at = ?1 WHERE id = ?3",
        params![at, reason, story_id],
    )
    .context("failed to park the Story")?;
    record_event(
        tx,
        project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&epic_id),
        },
        crate::domain::authority::AUTOPILOT_ACTOR_ID,
        "story.parked",
        &serde_json::json!({
            "field": "parked", "before": null, "after": reason,
            "session_id": session_id,
            "label": format!("Parked: {reason}"),
        }),
        &at,
    )?;
    Ok(())
}

/// Whether the policy parked `session_id`'s Story: the session ended because of it.
pub fn parked_session(conn: &Connection, session_id: &str) -> anyhow::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM events
          WHERE event_type = 'story.parked' AND json_extract(payload, '$.session_id') = ?1)",
        params![session_id],
        |r| r.get(0),
    )
    .context("failed to read whether the policy parked the session")
}

/// The reason `story_id` is Parked, or `None` when it is not.
pub fn parked_reason(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    conn.query_row(
        "SELECT parked_reason FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )
    .with_context(|| format!("Story {story_id:?} not found"))
}

/// A new session on a Parked Story ends the parking.
pub(crate) fn clear_parked_in_tx(
    tx: &Transaction,
    story_id: &str,
    actor_id: &str,
) -> anyhow::Result<()> {
    let Some(reason) = parked_reason(tx, story_id)? else {
        return Ok(());
    };
    let (project_id, epic_id): (String, String) = tx.query_row(
        "SELECT project_id, epic_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let at = now();
    tx.execute(
        "UPDATE stories SET parked_at = NULL, parked_reason = NULL, updated_at = ?1 WHERE id = ?2",
        params![at, story_id],
    )
    .context("failed to clear the Story's parking")?;
    record_event(
        tx,
        &project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&epic_id),
        },
        actor_id,
        "story.unparked",
        &serde_json::json!({
            "field": "parked", "before": reason, "after": null,
            "label": "A new session started on the Parked Story",
        }),
        &at,
    )?;
    Ok(())
}
