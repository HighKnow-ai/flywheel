//! The rate-limit facts of each `rate_limit_event` a session reports (ADR 48), kept per project and
//! limit type: the latest status, utilization, reset time and type. The Autopilot tick reads them to
//! lower the session cap; this module only stores and returns them.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use crate::timestamp::{format_rfc3339, now_rfc3339};

/// The latest reading of one limit type in one project.
#[derive(Debug, Clone, PartialEq)]
pub struct RateLimitFact {
    pub project_id: String,
    pub limit_type: String,
    pub status: String,
    pub utilization: Option<f64>,
    /// When the limit resets, as the stored RFC 3339 text.
    pub resets_at: Option<String>,
    pub observed_at: String,
}

/// The limit type of an event that names none.
pub const UNKNOWN_LIMIT_TYPE: &str = "unknown";

/// Store the facts of the sidecar's `rate_limit` event on the project of `session_id`. An event with
/// no `status` carries no reading and writes nothing. Returns whether a fact was written.
pub fn record_event(
    conn: &Connection,
    session_id: &str,
    event: &serde_json::Value,
) -> anyhow::Result<bool> {
    let Some(status) = event
        .get("status")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    let project_id: Option<String> = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1",
            params![session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(project_id) = project_id else {
        return Ok(false);
    };
    let limit_type = event
        .get("rateLimitType")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(UNKNOWN_LIMIT_TYPE);
    let utilization = event.get("utilization").and_then(|v| v.as_f64());
    let resets_at = event
        .get("resetsAt")
        .and_then(|v| v.as_i64())
        .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
        .map(format_rfc3339);
    conn.execute(
        "INSERT INTO rate_limit_facts (project_id, limit_type, status, utilization, resets_at, observed_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (project_id, limit_type) DO UPDATE SET
            status = excluded.status, utilization = excluded.utilization,
            resets_at = excluded.resets_at, observed_at = excluded.observed_at",
        params![project_id, limit_type, status, utilization, resets_at, now_rfc3339()],
    )
    .context("failed to store the rate-limit facts")?;
    Ok(true)
}

/// The project's latest facts, one per limit type, in the order of the type names.
pub fn facts_for_project(
    conn: &Connection,
    project_id: &str,
) -> anyhow::Result<Vec<RateLimitFact>> {
    let mut stmt = conn.prepare(
        "SELECT project_id, limit_type, status, utilization, resets_at, observed_at
         FROM rate_limit_facts WHERE project_id = ?1 ORDER BY limit_type",
    )?;
    let rows = stmt.query_map(params![project_id], |r| {
        Ok(RateLimitFact {
            project_id: r.get(0)?,
            limit_type: r.get(1)?,
            status: r.get(2)?,
            utilization: r.get(3)?,
            resets_at: r.get(4)?,
            observed_at: r.get(5)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("failed to read the project's rate-limit facts")
}
