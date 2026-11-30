//! A Story's Risk lane (ADR 50, decision #2098): the blast radius of its change. Shaping guesses it
//! from the paths the Story names; the landing check reads it again from the real diff, through the
//! project's lane command, and that reading replaces the guess.
//!
//! Only Autopilot's landing check writes a reading, as Autopilot, so Authority checks the grant and
//! the event carries its id. A project with no lane command keeps the lane its Stories have, and a
//! Story with none counts as contained.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::authority::{require, Act, Record, AUTOPILOT_ACTOR_ID};
use crate::domain::run_ledger::handed_off_head;
use crate::domain::{now, record_event, EventScope};

/// The Risk lane a Story carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLane {
    Contained,
    Wide,
    OneWay,
}

impl RiskLane {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLane::Contained => "contained",
            RiskLane::Wide => "wide",
            RiskLane::OneWay => "one_way",
        }
    }

    /// The stored text, or the lane command's own (`one-way`).
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "contained" => Some(RiskLane::Contained),
            "wide" => Some(RiskLane::Wide),
            "one_way" | "one-way" => Some(RiskLane::OneWay),
            _ => None,
        }
    }
}

/// Where a stored lane came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneSource {
    Shaping,
    Landing,
}

/// A Story's stored lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryLane {
    pub lane: RiskLane,
    pub source: LaneSource,
    pub rule: Option<String>,
    /// The head the landing check read.
    pub head_sha: Option<String>,
}

/// Files whose change is one-way in every project: they decide what Autopilot runs, so only the
/// Developer merges a change to them. A lane command cannot lower this.
pub const ONE_WAY_PATHS: [&str; 1] = [crate::domain::adapter_config::ADAPTER_FILE];

/// The first of `paths` that is one-way by this rule.
pub fn one_way_path<S: AsRef<str>>(paths: &[S]) -> Option<&str> {
    paths
        .iter()
        .map(AsRef::as_ref)
        .find(|path| ONE_WAY_PATHS.contains(&path.trim_start_matches("./")))
}

/// The lane command's reading, raised to one-way when the diff touches a path of [`ONE_WAY_PATHS`].
pub fn with_one_way_rule(
    lane: RiskLane,
    rule: String,
    touched: Option<&str>,
) -> (RiskLane, String) {
    match touched {
        Some(path) => (RiskLane::OneWay, format!("it changes {path}")),
        None => (lane, rule),
    }
}

/// The last line of a lane command's output that is a JSON object with a `lane`, and its `rule`.
pub fn parse_lane_output(output: &str) -> Option<(RiskLane, String)> {
    output.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let lane = RiskLane::parse(value.get("lane")?.as_str()?)?;
        let rule = value
            .get("rule")
            .and_then(|r| r.as_str())
            .unwrap_or_default()
            .to_string();
        Some((lane, rule))
    })
}

/// The longest lane command Flywheel stores.
pub const LANE_COMMAND_MAX_LEN: usize = 500;

pub fn story_lane(conn: &Connection, story_id: &str) -> anyhow::Result<Option<StoryLane>> {
    let row: Option<(String, String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT lane, source, rule, head_sha FROM story_lanes WHERE story_id = ?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .context("failed to read the Story's lane")?;
    Ok(row.and_then(|(lane, source, rule, head_sha)| {
        Some(StoryLane {
            lane: RiskLane::parse(&lane)?,
            source: if source == "landing" {
                LaneSource::Landing
            } else {
                LaneSource::Shaping
            },
            rule,
            head_sha,
        })
    }))
}

pub fn lane_command(conn: &Connection, project_id: &str) -> anyhow::Result<Option<String>> {
    conn.query_row(
        "SELECT lane_command FROM projects WHERE id = ?1",
        params![project_id],
        |r| r.get(0),
    )
    .optional()?
    .with_context(|| format!("project {project_id:?} not found"))
}

/// Set the project's lane command, or clear it with `None`: the Developer's Shape act. One line, at
/// most [`LANE_COMMAND_MAX_LEN`] characters.
pub fn set_lane_command(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    command: Option<&str>,
) -> anyhow::Result<()> {
    require(conn, actor_id, Act::Shape, Record::None)?;
    let command = command.map(str::trim).filter(|c| !c.is_empty());
    if let Some(command) = command {
        anyhow::ensure!(
            !command.contains('\n') && command.chars().count() <= LANE_COMMAND_MAX_LEN,
            "The lane command must be one line of at most {LANE_COMMAND_MAX_LEN} characters."
        );
    }
    let changed = conn
        .execute(
            "UPDATE projects SET lane_command = ?1 WHERE id = ?2",
            params![command, project_id],
        )
        .context("failed to set the lane command")?;
    anyhow::ensure!(changed == 1, "project {project_id:?} not found");
    Ok(())
}

/// Store what the landing check read from the diff up to `head`, as Autopilot. The Story's Epic must
/// hold a live grant. The event is written only when the lane changed.
pub fn record_landing_lane(
    conn: &mut Connection,
    story_id: &str,
    lane: RiskLane,
    rule: &str,
    head: &str,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, AUTOPILOT_ACTOR_ID, Act::Merge, Record::Story(story_id))?;
    let (project_id, epic_id, key): (String, String, String) = tx
        .query_row(
            "SELECT project_id, epic_id, key FROM stories WHERE id = ?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .with_context(|| format!("Story {story_id:?} not found"))?;
    let before = story_lane(&tx, story_id)?.map(|l| l.lane);
    let at = now();
    tx.execute(
        "INSERT INTO story_lanes (story_id, lane, source, rule, head_sha, classified_at) \
         VALUES (?1, ?2, 'landing', ?3, ?4, ?5) \
         ON CONFLICT (story_id) DO UPDATE SET lane = ?2, source = 'landing', rule = ?3, \
         head_sha = ?4, classified_at = ?5",
        params![story_id, lane.as_str(), rule, head, at],
    )
    .context("failed to store the Story's lane")?;
    if before != Some(lane) {
        record_event(
            &tx,
            &project_id,
            "story",
            story_id,
            EventScope {
                story_id: Some(story_id),
                epic_id: Some(&epic_id),
            },
            AUTOPILOT_ACTOR_ID,
            "story.lane_set",
            &serde_json::json!({
                "field": "risk_lane",
                "before": before.map(RiskLane::as_str),
                "after": lane.as_str(),
                "label": format!("{key} is in the {} lane: {rule}", lane.as_str()),
            }),
            &at,
        )?;
    }
    tx.commit().context("failed to commit the Story's lane")
}

/// Store Shaping's guess from the paths the Story names. The guess never replaces a reading of the
/// landing check, and it is no act of the Developer's: it is written as the system actor, and an event
/// is written only when the lane changed.
pub fn record_shaping_lane(
    conn: &mut Connection,
    story_id: &str,
    lane: RiskLane,
    rule: &str,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    let (project_id, epic_id, key): (String, String, String) = tx
        .query_row(
            "SELECT project_id, epic_id, key FROM stories WHERE id = ?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .with_context(|| format!("Story {story_id:?} not found"))?;
    let before = story_lane(&tx, story_id)?;
    if before
        .as_ref()
        .is_some_and(|l| l.source == LaneSource::Landing)
    {
        return Ok(());
    }
    let at = now();
    tx.execute(
        "INSERT INTO story_lanes (story_id, lane, source, rule, head_sha, classified_at) \
         VALUES (?1, ?2, 'shaping', ?3, NULL, ?4) \
         ON CONFLICT (story_id) DO UPDATE SET lane = ?2, rule = ?3, classified_at = ?4 \
         WHERE source = 'shaping'",
        params![story_id, lane.as_str(), rule, at],
    )
    .context("failed to store the Story's lane guess")?;
    let before = before.map(|l| l.lane);
    if before != Some(lane) {
        record_event(
            &tx,
            &project_id,
            "story",
            story_id,
            EventScope {
                story_id: Some(story_id),
                epic_id: Some(&epic_id),
            },
            AUTOPILOT_ACTOR_ID,
            "story.lane_set",
            &serde_json::json!({
                "field": "risk_lane",
                "before": before.map(RiskLane::as_str),
                "after": lane.as_str(),
                "label": format!("{key} is guessed in the {} lane: {rule}", lane.as_str()),
            }),
            &at,
        )?;
    }
    tx.commit()
        .context("failed to commit the Story's lane guess")
}

/// The lane the plan reads for a Story: the stored one.
pub fn effective_lane(conn: &Connection, story_id: &str) -> anyhow::Result<Option<RiskLane>> {
    Ok(story_lane(conn, story_id)?.map(|l| l.lane))
}

/// Whether the Story's lane is settled for a Landing. A project with a lane command needs the
/// landing check's reading of the head the Story last handed off. A project with none keeps the
/// lane its Stories have.
pub fn lane_settled(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    let project_id: String = conn.query_row(
        "SELECT project_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    if lane_command(conn, &project_id)?.is_none() {
        return Ok(true);
    }
    landing_read_at_head(conn, story_id)
}

/// Whether the landing check has read the Story's lane at the head it last handed off.
pub fn landing_read_at_head(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    let head = handed_off_head(conn, story_id)?;
    Ok(story_lane(conn, story_id)?.is_some_and(|l| {
        l.source == LaneSource::Landing && l.head_sha.is_some() && l.head_sha == head
    }))
}

/// Remember that the landing check read the Story's diff at `head`, whatever it found. A project with
/// no lane command stores a lane only for a one-way path, so this is what stops the next tick from
/// reading the same head again. It changes no lane.
pub fn mark_lane_read(conn: &Connection, story_id: &str, head: &str) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO story_lane_reads (story_id, head_sha) VALUES (?1, ?2) \
         ON CONFLICT (story_id) DO UPDATE SET head_sha = ?2",
        params![story_id, head],
    )
    .context("failed to remember the lane read")?;
    Ok(())
}

/// Whether [`mark_lane_read`] remembered a read at the head the Story last handed off.
pub fn lane_read_marked(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    let marked: Option<String> = conn
        .query_row(
            "SELECT head_sha FROM story_lane_reads WHERE story_id = ?1",
            params![story_id],
            |r| r.get(0),
        )
        .optional()
        .context("failed to read the lane read marker")?;
    Ok(marked.is_some() && marked == handed_off_head(conn, story_id)?)
}

/// Why the Story may not join this Landing, from its stored lane. A one-way Story is prepare-only:
/// Autopilot never merges it. A wide Story lands only in a Batch of its own (`solo`).
pub fn landing_refusal(conn: &Connection, story_id: &str, solo: bool) -> Option<String> {
    match effective_lane(conn, story_id).ok().flatten()? {
        RiskLane::OneWay => {
            Some("its Risk lane is one-way: it waits for the Developer's Merge".into())
        }
        RiskLane::Wide if !solo => Some("its Risk lane is wide: it lands alone".into()),
        _ => None,
    }
}
