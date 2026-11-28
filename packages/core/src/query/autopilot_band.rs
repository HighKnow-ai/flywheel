//! The Autopilot band's one read (decision #2094, issue #2116): what Autopilot runs in a project, what
//! it has batched, what waits at the Merge gate, and what a red Batch sent back. The board's band, the
//! andon strip's Autopilot block and each Epic row's "Autopilot on" all read this one value.
//!
//! Database only, so the command takes it under the board lock and lets go at once: the gate's
//! progress is the Batch's own times against [`GATE_EXPECTED_MINUTES`], never a question to git or a
//! forge.
//!
//! - **Running**: the project's live unattended sessions, with the Story each works on.
//! - **Forming**: the Batch still taking Stories, with the time it closes if it does not fill first.
//! - **Gate**: the Batch whose Landing waits on the Merge gate (`landing`, `relanding` or `held`).
//! - **Returned**: Running Stories whose latest Correction is Autopilot's and that no session has
//!   worked on since. A third Correction escalates the Story, which is a Needs you item, not here.
//! - **Epics**: each Epic whose grant is live.

use anyhow::Context;
use jiff::{SignedDuration, Timestamp};
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::authority::AUTOPILOT_ACTOR_ID;
use crate::domain::autopilot_limits::{BATCH_SIZE, BATCH_WAIT_MINUTES, SESSION_CAP};
use crate::domain::run_ledger::ESCALATION_CORRECTIONS;
use crate::timestamp::{format_rfc3339, parse_rfc3339};

/// How long a Batch's Merge gate usually takes. The gate's progress bar fills against it.
pub const GATE_EXPECTED_MINUTES: i64 = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandStory {
    pub story_id: String,
    pub key: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandRunning {
    pub story: BandStory,
    pub session_id: String,
    pub started_at: String,
    /// The Story's *doing* Task, if it has one.
    pub doing_task_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandForming {
    pub batch_id: String,
    pub opened_at: String,
    /// When the Batch closes with the Stories it has, unless it fills first.
    pub closes_at: String,
    /// The Stories at which it closes at once.
    pub size: usize,
    pub stories: Vec<BandStory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandGate {
    pub batch_id: String,
    /// `landing`, `relanding` or `held`.
    pub state: String,
    /// When the Batch closed and its Landing began.
    pub started_at: String,
    pub expected_minutes: i64,
    pub gate_reruns: i64,
    pub request_url: Option<String>,
    pub note: Option<String>,
    pub stories: Vec<BandStory>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandReturned {
    pub story: BandStory,
    /// How many Corrections the Story has taken.
    pub corrections: i64,
    /// The Correction at which the Story escalates.
    pub of: i64,
    /// What the latest Correction says.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandEpic {
    pub epic_id: String,
    pub key: String,
    pub title: String,
    pub granted_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BandLanded {
    pub stories: i64,
    pub batches: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutopilotBand {
    pub paused: bool,
    pub session_cap: usize,
    pub epics: Vec<BandEpic>,
    pub running: Vec<BandRunning>,
    pub forming: Option<BandForming>,
    pub gate: Option<BandGate>,
    pub returned: Vec<BandReturned>,
    /// Batches that landed since the start of the UTC day of `now`.
    pub landed_today: BandLanded,
}

/// The band of `project_id` as of `now` (RFC 3339 text, only for the day "landed today" counts from).
pub fn autopilot_band(
    conn: &Connection,
    project_id: &str,
    now: &str,
) -> anyhow::Result<AutopilotBand> {
    Ok(AutopilotBand {
        paused: crate::domain::autopilot_pause::is_paused(conn, project_id)?,
        session_cap: SESSION_CAP,
        epics: granted_epics(conn, project_id)?,
        running: running(conn, project_id)?,
        forming: forming(conn, project_id)?,
        gate: gate(conn, project_id)?,
        returned: returned(conn, project_id)?,
        landed_today: landed_today(conn, project_id, now)?,
    })
}

fn granted_epics(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<BandEpic>> {
    conn.prepare(
        "SELECT e.id, e.key, e.title, g.granted_at FROM grants g JOIN epics e ON e.id = g.epic_id \
         JOIN milestones m ON m.id = e.milestone_id \
         WHERE g.project_id = ?1 AND g.withdrawn_at IS NULL ORDER BY m.rank, e.rank, e.id",
    )?
    .query_map(params![project_id], |r| {
        Ok(BandEpic {
            epic_id: r.get(0)?,
            key: r.get(1)?,
            title: r.get(2)?,
            granted_at: r.get(3)?,
        })
    })?
    .collect::<Result<_, _>>()
    .context("failed to read the Epics under Autopilot")
}

fn running(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<BandRunning>> {
    conn.prepare(
        "SELECT s.id, s.key, s.title, r.id, r.started_at, \
            (SELECT t.title FROM tasks t WHERE t.story_id = s.id AND t.state = 'doing') \
         FROM sessions r JOIN stories s ON s.id = r.story_id \
         WHERE r.project_id = ?1 AND r.mode = 'unattended' AND r.status = 'running' \
         ORDER BY r.started_at, r.id",
    )?
    .query_map(params![project_id], |r| {
        Ok(BandRunning {
            story: BandStory {
                story_id: r.get(0)?,
                key: r.get(1)?,
                title: r.get(2)?,
            },
            session_id: r.get(3)?,
            started_at: r.get(4)?,
            doing_task_title: r.get(5)?,
        })
    })?
    .collect::<Result<_, _>>()
    .context("failed to read the unattended sessions")
}

fn batch_stories(conn: &Connection, batch_id: &str) -> anyhow::Result<Vec<BandStory>> {
    conn.prepare(
        "SELECT s.id, s.key, s.title FROM batch_stories bs JOIN stories s ON s.id = bs.story_id \
         WHERE bs.batch_id = ?1 ORDER BY bs.position",
    )?
    .query_map(params![batch_id], |r| {
        Ok(BandStory {
            story_id: r.get(0)?,
            key: r.get(1)?,
            title: r.get(2)?,
        })
    })?
    .collect::<Result<_, _>>()
    .context("failed to read the Stories of a Batch")
}

fn forming(conn: &Connection, project_id: &str) -> anyhow::Result<Option<BandForming>> {
    let open: Option<(String, String)> = conn
        .query_row(
            "SELECT id, opened_at FROM batches WHERE project_id = ?1 AND state = 'forming' AND solo = 0",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .context("failed to read the forming Batch")?;
    let Some((batch_id, opened_at)) = open else {
        return Ok(None);
    };
    let closes_at = parse_rfc3339(&opened_at)
        .and_then(|opened: Timestamp| {
            opened
                .checked_add(SignedDuration::from_mins(BATCH_WAIT_MINUTES))
                .ok()
        })
        .map_or_else(|| opened_at.clone(), format_rfc3339);
    Ok(Some(BandForming {
        stories: batch_stories(conn, &batch_id)?,
        batch_id,
        opened_at,
        closes_at,
        size: BATCH_SIZE,
    }))
}

fn gate(conn: &Connection, project_id: &str) -> anyhow::Result<Option<BandGate>> {
    let row = conn
        .query_row(
            "SELECT b.id, b.state, b.closed_at, b.opened_at, b.gate_reruns, b.note, l.request_url \
             FROM batches b LEFT JOIN landings l ON l.id = b.landing_id \
             WHERE b.project_id = ?1 AND b.state IN ('landing', 'relanding', 'held') \
             ORDER BY COALESCE(b.closed_at, b.opened_at) DESC, b.id DESC LIMIT 1",
            params![project_id],
            |r| {
                let closed_at: Option<String> = r.get(2)?;
                let opened_at: String = r.get(3)?;
                Ok(BandGate {
                    batch_id: r.get(0)?,
                    state: r.get(1)?,
                    started_at: closed_at.unwrap_or(opened_at),
                    expected_minutes: GATE_EXPECTED_MINUTES,
                    gate_reruns: r.get(4)?,
                    note: r.get(5)?,
                    request_url: r.get(6)?,
                    stories: Vec::new(),
                })
            },
        )
        .optional()
        .context("failed to read the Batch at the gate")?;
    row.map(|gate| {
        Ok(BandGate {
            stories: batch_stories(conn, &gate.batch_id)?,
            ..gate
        })
    })
    .transpose()
}

fn returned(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<BandReturned>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.key, s.title, \
            (SELECT COUNT(*) FROM run_ledger l WHERE l.subject_type = 'story' AND l.subject_id = s.id AND l.kind = 'correction'), \
            (SELECT l.evidence_ref FROM run_ledger l WHERE l.subject_type = 'story' AND l.subject_id = s.id \
                AND l.kind = 'correction' ORDER BY l.recorded_at DESC, l.id DESC LIMIT 1) \
         FROM stories s JOIN epics e ON e.id = s.epic_id JOIN milestones m ON m.id = e.milestone_id \
         WHERE s.project_id = ?1 AND s.state = 'running' \
           AND NOT EXISTS (SELECT 1 FROM sessions r WHERE r.story_id = s.id AND r.status IN ('running', 'blocked')) \
           AND (SELECT l.actor_id FROM run_ledger l WHERE l.subject_type = 'story' AND l.subject_id = s.id \
                  AND l.kind = 'correction' ORDER BY l.recorded_at DESC, l.id DESC LIMIT 1) = ?2 \
           AND NOT EXISTS (SELECT 1 FROM sessions r WHERE r.story_id = s.id AND r.started_at >= \
                  (SELECT MAX(l.recorded_at) FROM run_ledger l WHERE l.subject_type = 'story' \
                     AND l.subject_id = s.id AND l.kind = 'correction')) \
         ORDER BY m.rank, e.rank, s.rank, s.id",
    )?;
    let rows: Vec<BandReturned> = stmt
        .query_map(params![project_id, AUTOPILOT_ACTOR_ID], |r| {
            Ok(BandReturned {
                story: BandStory {
                    story_id: r.get(0)?,
                    key: r.get(1)?,
                    title: r.get(2)?,
                },
                corrections: r.get(3)?,
                of: ESCALATION_CORRECTIONS,
                reason: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the returned Stories")?;
    Ok(rows
        .into_iter()
        .filter(|r| r.corrections < ESCALATION_CORRECTIONS)
        .collect())
}

fn landed_today(conn: &Connection, project_id: &str, now: &str) -> anyhow::Result<BandLanded> {
    // Stored times start with their UTC date, so a date prefix is the start of that day.
    let day = now.get(..10).unwrap_or(now);
    let (batches, stories) = conn
        .query_row(
            "SELECT COUNT(DISTINCT b.id), COUNT(bs.story_id) FROM batches b \
             LEFT JOIN batch_stories bs ON bs.batch_id = b.id \
             WHERE b.project_id = ?1 AND b.state = 'landed' AND b.closed_at >= ?2",
            params![project_id, day],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("failed to count today's landed Batches")?;
    Ok(BandLanded { stories, batches })
}
