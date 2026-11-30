//! The read that fills the plan's [`Snapshot`]: database only, so a tick takes it under the board
//! lock and lets go before anything runs.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use std::collections::HashMap;

use super::rules::{
    FormingBatch, LandingKind, LimitStatus, LimitView, ProjectView, Snapshot, StoryView,
};
use crate::domain::authority::AUTOPILOT_ACTOR_ID;
use crate::domain::landing::{read_settings, route_for, Route};
use crate::domain::rate_limit::facts_for_project;
use crate::domain::run_ledger::{
    correction_count, handed_off_head, run_of_record, ESCALATION_CORRECTIONS,
};
use crate::domain::session_policy::parked_reason;
use crate::domain::shape_check::{shape_check, shape_input_for_story, ShapeCheck, ShapeRefusal};
use crate::domain::story::StoryState;
use crate::domain::story_blockers::start_blocker;
use crate::domain::story_lane::{effective_lane, lane_settled};
use crate::domain::story_spend::remaining;
use crate::timestamp::parse_rfc3339;

/// Whether any Epic holds a live grant. With none, a tick has nothing to plan.
pub fn any_live_grant(conn: &Connection) -> anyhow::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM grants WHERE withdrawn_at IS NULL)",
        [],
        |r| r.get(0),
    )
    .context("failed to look for a live grant")
}

fn status_of(text: &str) -> LimitStatus {
    match text {
        "rejected" => LimitStatus::Rejected,
        "allowed_warning" => LimitStatus::Warning,
        _ => LimitStatus::Allowed,
    }
}

/// Read the board as the plan sees it: for each active project, its running unattended sessions,
/// its stored rate-limit facts and its Ready Stories in execution order (Milestone, Epic, Story
/// rank), each with whether its Epic holds a live grant.
pub fn load_snapshot(conn: &Connection) -> anyhow::Result<Snapshot> {
    load_snapshot_with_remotes(conn, &HashMap::new())
}

/// The id and repository path of each active project, so a caller can ask git about each before it
/// takes the snapshot.
pub fn active_repos(conn: &Connection) -> anyhow::Result<Vec<(String, String)>> {
    conn.prepare("SELECT id, repo_path FROM projects WHERE status = 'active' ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()
        .context("failed to read the projects' repositories")
}

/// [`load_snapshot`] where `remotes` holds the URL of each project's `origin` (git is asked before
/// the board lock is taken, never under it). A project absent from `remotes` has none.
pub fn load_snapshot_with_remotes(
    conn: &Connection,
    remotes: &HashMap<String, String>,
) -> anyhow::Result<Snapshot> {
    load_snapshot_with(conn, remotes, &HashMap::new())
}

/// What the Shape check needs about a Ready Story that the board does not hold. A caller learns it
/// before it takes the board lock: the Context packet needs git, and the forge knows the sub-issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShapeFacts {
    /// The Context packet's estimated tokens; `None` when none was measured.
    pub packet_tokens: Option<usize>,
    pub open_sub_issues: u32,
}

/// [`load_snapshot_with_remotes`] where `facts` holds the [`ShapeFacts`] of each Ready Story the
/// Shape check judges. A Story absent from `facts` has the defaults.
pub fn load_snapshot_with(
    conn: &Connection,
    remotes: &HashMap<String, String>,
    facts: &HashMap<String, ShapeFacts>,
) -> anyhow::Result<Snapshot> {
    let project_ids: Vec<String> = conn
        .prepare("SELECT id FROM projects WHERE status = 'active' ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()
        .context("failed to read the projects")?;

    let mut projects = Vec::with_capacity(project_ids.len());
    for id in project_ids {
        let running_unattended: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE project_id = ?1 AND mode = 'unattended' AND status = 'running'",
            params![id],
            |r| r.get(0),
        )?;
        let limits = facts_for_project(conn, &id)?
            .into_iter()
            .map(|fact| LimitView {
                status: status_of(&fact.status),
                limit_type: fact.limit_type,
                utilization: fact.utilization,
                resets_at: fact.resets_at.as_deref().and_then(parse_rfc3339),
            })
            .collect();
        let paused = crate::domain::autopilot_pause::is_paused(conn, &id)?;
        projects.push(ProjectView {
            paused,
            running_unattended: usize::try_from(running_unattended).unwrap_or_default(),
            limits,
            stories: corrected_stories(conn, &id)?
                .into_iter()
                .chain(ready_stories(conn, &id, facts)?)
                .chain(in_review_stories(conn, &id)?)
                .collect(),
            landing: landing_kind(conn, &id, remotes.get(&id).map(String::as_str)),
            forming: forming_batch(conn, &id)?,
            id,
        });
    }

    let last_served_project = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE mode = 'unattended' ORDER BY started_at DESC, id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Snapshot {
        projects,
        last_served_project,
    })
}

fn ready_stories(
    conn: &Connection,
    project_id: &str,
    facts: &HashMap<String, ShapeFacts>,
) -> anyhow::Result<Vec<StoryView>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.prepare_only, \
                EXISTS (SELECT 1 FROM grants g WHERE g.epic_id = s.epic_id AND g.withdrawn_at IS NULL) \
         FROM stories s \
         JOIN epics e ON e.id = s.epic_id \
         JOIN milestones m ON m.id = e.milestone_id \
         WHERE s.project_id = ?1 AND s.state = 'ready' \
         ORDER BY m.rank, e.rank, s.rank, s.id",
    )?;
    let rows: Vec<(String, bool, bool)> = stmt
        .query_map(params![project_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the Ready Stories")?;
    rows.into_iter()
        .map(|(id, prepare_only, granted)| {
            // A Story with no grant is never started, so nothing needs asking about it.
            let blocked = if granted && !prepare_only {
                match start_obstacle(conn, &id)? {
                    Some(reason) => Some(reason),
                    None => shape_refusal(conn, &id, facts.get(&id).copied().unwrap_or_default())?,
                }
            } else {
                None
            };
            Ok(StoryView {
                id,
                state: StoryState::Ready,
                granted,
                prepare_only,
                blocked,
                lane: None,
                corrected: false,
                landable: false,
            })
        })
        .collect()
}

/// The Ready Stories of an Epic that holds a live grant: the Stories whose Context packet a tick
/// measures before it takes the snapshot.
pub fn granted_ready_ids(conn: &Connection) -> anyhow::Result<Vec<String>> {
    conn.prepare(
        "SELECT s.id FROM stories s JOIN projects p ON p.id = s.project_id \
         WHERE s.state = 'ready' AND p.status = 'active' AND s.prepare_only = 0 \
           AND EXISTS (SELECT 1 FROM grants g WHERE g.epic_id = s.epic_id AND g.withdrawn_at IS NULL) \
         ORDER BY s.id",
    )?
    .query_map([], |r| r.get(0))?
    .collect::<Result<_, _>>()
    .context("failed to read the granted Ready Stories")
}

/// The Context packet's estimated tokens of each Story, read on a connection of its own to the
/// database at `path`. A Story whose packet cannot be built has no entry.
pub fn measure_packets(path: &str, story_ids: &[String]) -> HashMap<String, ShapeFacts> {
    let mut sizes = HashMap::new();
    if path.is_empty() || story_ids.is_empty() {
        return sizes;
    }
    let side = match Connection::open(path)
        .map_err(anyhow::Error::from)
        .and_then(|c| crate::db::apply_pragmas(&c).map(|()| c))
    {
        Ok(side) => side,
        Err(e) => {
            eprintln!("autopilot: failed to open a connection to measure packets: {e:#}");
            return sizes;
        }
    };
    for id in story_ids {
        if let Ok(size) = crate::context_packet::context_packet_size(&side, id) {
            sizes.insert(
                id.clone(),
                ShapeFacts {
                    packet_tokens: Some(size.approx_tokens),
                    open_sub_issues: 0,
                },
            );
        }
    }
    sizes
}

/// What the Shape check refuses in the Ready Story, as one sentence, or `None` when it passes. The
/// plan skips a refused Story with this reason.
fn shape_refusal(
    conn: &Connection,
    story_id: &str,
    facts: ShapeFacts,
) -> anyhow::Result<Option<String>> {
    let mut input = shape_input_for_story(conn, story_id)?;
    input.packet_tokens = facts.packet_tokens;
    input.open_sub_issues = facts.open_sub_issues;
    Ok(match shape_check(&input) {
        ShapeCheck::Pass => None,
        ShapeCheck::Refused(reasons) => Some(format!(
            "the Shape check refuses it: {}",
            reasons
                .iter()
                .map(ShapeRefusal::words)
                .collect::<Vec<_>>()
                .join(" ")
        )),
    })
}

/// What stops a start of the Story now: escalated, parked, a spent spend cap, or blocked.
fn start_obstacle(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    let corrections = correction_count(conn, story_id)?;
    if corrections >= ESCALATION_CORRECTIONS {
        return Ok(Some(format!(
            "escalated: {corrections} corrections, the Developer decides"
        )));
    }
    if let Some(reason) = parked_reason(conn, story_id)? {
        return Ok(Some(format!("parked: {reason}")));
    }
    if let Some(reason) = remaining(conn, story_id)?.words() {
        return Ok(Some(reason));
    }
    Ok(start_blocker(conn, story_id))
}

/// The Running Stories whose latest Correction row is Autopilot's and that no session has worked on
/// since: the Merge gate sent each one back, and the plan starts it again.
fn corrected_stories(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<StoryView>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.prepare_only, \
                EXISTS (SELECT 1 FROM grants g WHERE g.epic_id = s.epic_id AND g.withdrawn_at IS NULL) \
         FROM stories s \
         JOIN epics e ON e.id = s.epic_id \
         JOIN milestones m ON m.id = e.milestone_id \
         WHERE s.project_id = ?1 AND s.state = 'running' \
           AND NOT EXISTS (SELECT 1 FROM sessions r WHERE r.story_id = s.id AND r.status IN ('running', 'blocked')) \
           AND (SELECT l.actor_id FROM run_ledger l WHERE l.subject_type = 'story' AND l.subject_id = s.id \
                  AND l.kind = 'correction' ORDER BY l.recorded_at DESC, l.id DESC LIMIT 1) = ?2 \
           AND NOT EXISTS (SELECT 1 FROM sessions r WHERE r.story_id = s.id AND r.started_at >= \
                  (SELECT MAX(l.recorded_at) FROM run_ledger l WHERE l.subject_type = 'story' \
                     AND l.subject_id = s.id AND l.kind = 'correction')) \
         ORDER BY m.rank, e.rank, s.rank, s.id",
    )?;
    let rows: Vec<(String, bool, bool)> = stmt
        .query_map(params![project_id, AUTOPILOT_ACTOR_ID], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the corrected Stories")?;
    rows.into_iter()
        .map(|(id, prepare_only, granted)| {
            let blocked = if granted && !prepare_only {
                start_obstacle(conn, &id)?
            } else {
                None
            };
            Ok(StoryView {
                id,
                state: StoryState::Running,
                granted,
                prepare_only,
                blocked,
                lane: None,
                corrected: true,
                landable: false,
            })
        })
        .collect()
}

/// A Batch needs a forge to ask or a landing command. A setting `route_for` refuses lands nothing
/// in a Batch: the Developer's Merge says why.
fn landing_kind(conn: &Connection, project_id: &str, remote_url: Option<&str>) -> LandingKind {
    let route =
        read_settings(conn, project_id).and_then(|settings| route_for(&settings, remote_url));
    match route {
        Ok(Route::Request(_) | Route::Command(_)) => LandingKind::Batch,
        _ => LandingKind::Single,
    }
}

fn forming_batch(conn: &Connection, project_id: &str) -> anyhow::Result<Option<FormingBatch>> {
    let open: Option<(String, String)> = conn
        .query_row(
            "SELECT id, opened_at FROM batches WHERE project_id = ?1 AND state = 'forming' AND solo = 0",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((id, opened_at)) = open else {
        return Ok(None);
    };
    let story_ids = conn
        .prepare("SELECT story_id FROM batch_stories WHERE batch_id = ?1 ORDER BY position")?
        .query_map(params![id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(parse_rfc3339(&opened_at).map(|opened_at| FormingBatch {
        id,
        opened_at,
        story_ids,
    }))
}

/// The Stories In review, in execution order, each with whether its Checks passed.
fn in_review_stories(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<StoryView>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.prepare_only, \
                EXISTS (SELECT 1 FROM grants g WHERE g.epic_id = s.epic_id AND g.withdrawn_at IS NULL) \
         FROM stories s \
         JOIN epics e ON e.id = s.epic_id \
         JOIN milestones m ON m.id = e.milestone_id \
         WHERE s.project_id = ?1 AND s.state = 'in_review' \
         ORDER BY m.rank, e.rank, s.rank, s.id",
    )?;
    let rows: Vec<(String, bool, bool)> = stmt
        .query_map(params![project_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the Stories In review")?;
    rows.into_iter()
        .map(|(id, prepare_only, granted)| {
            Ok(StoryView {
                corrected: false,
                landable: granted
                    && !prepare_only
                    && correction_count(conn, &id)? < ESCALATION_CORRECTIONS
                    && !request_closed(conn, &id)?
                    && checks_passed(conn, &id)?
                    && lane_settled(conn, &id)?,
                lane: effective_lane(conn, &id)?,
                id,
                state: StoryState::InReview,
                granted,
                prepare_only,
                blocked: None,
            })
        })
        .collect()
}

/// The Story's latest Batch ended with its request closed, not merged: Autopilot does not land it
/// again, the Developer decides.
fn request_closed(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    conn.query_row(
        "SELECT COALESCE((SELECT b.state = 'closed' FROM batch_stories bs JOIN batches b ON b.id = bs.batch_id \
            WHERE bs.story_id = ?1 ORDER BY b.opened_at DESC, b.id DESC LIMIT 1), 0)",
        params![story_id],
        |r| r.get(0),
    )
    .context("failed to read the Story's latest Batch")
}

/// Every criterion of the Story has a Check, each Check passed at the head the Story last handed
/// off, and no session of the Story is live.
pub fn checks_passed(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    if handed_off_head(conn, story_id)?.is_none() {
        return Ok(false);
    }
    let (criteria, checks): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), COUNT(k.id) FROM acceptance_criteria c \
         LEFT JOIN checks k ON k.criterion_id = c.id WHERE c.story_id = ?1",
        params![story_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let live: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sessions WHERE story_id = ?1 AND status IN ('running', 'blocked'))",
        params![story_id],
        |r| r.get(0),
    )?;
    if criteria == 0 || criteria != checks || live {
        return Ok(false);
    }
    let rows = run_of_record(conn, story_id)?;
    Ok(i64::try_from(rows.len()).is_ok_and(|n| n == checks)
        && rows.iter().all(|r| r.verdict == "passed"))
}
