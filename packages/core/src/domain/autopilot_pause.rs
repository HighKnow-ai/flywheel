//! Pause: the Developer's per-project switch that Autopilot's tick reads (ADR 46). Pausing writes no
//! grant and stops no session; the plan only starts nothing new in a paused project.

use anyhow::Context;
use rusqlite::{params, Connection};

use crate::domain::authority::{require, Act, Record};
use crate::domain::{now, record_event, EventScope};

/// Whether the project is paused.
pub fn is_paused(conn: &Connection, project_id: &str) -> anyhow::Result<bool> {
    conn.query_row(
        "SELECT autopilot_paused FROM projects WHERE id = ?1",
        params![project_id],
        |r| r.get(0),
    )
    .with_context(|| format!("project {project_id:?} not found"))
}

/// Pause the project. Developer only. Returns whether the switch changed; a paused project writes
/// nothing.
pub fn pause_project(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
) -> anyhow::Result<bool> {
    set_paused(conn, actor_id, project_id, true)
}

/// Resume the project. Developer only. Returns whether the switch changed.
pub fn resume_project(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
) -> anyhow::Result<bool> {
    set_paused(conn, actor_id, project_id, false)
}

fn set_paused(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    paused: bool,
) -> anyhow::Result<bool> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    if is_paused(&tx, project_id)? == paused {
        return Ok(false);
    }
    tx.execute(
        "UPDATE projects SET autopilot_paused = ?1 WHERE id = ?2",
        params![paused, project_id],
    )
    .context("failed to write the pause switch")?;
    let (event_type, label) = if paused {
        ("project.autopilot_paused", "Paused Autopilot")
    } else {
        ("project.autopilot_resumed", "Resumed Autopilot")
    };
    record_event(
        &tx,
        project_id,
        "project",
        project_id,
        EventScope::default(),
        actor_id,
        event_type,
        &serde_json::json!({ "label": label }),
        &now(),
    )?;
    tx.commit().context("failed to commit the pause switch")?;
    Ok(true)
}
