//! The thin step that runs each action of the plan, and the tick that runs plan then apply (ADR 50).
//!
//! Following ADR 0024, the tick holds the board lock only for database work: the snapshot and the
//! Skip writes. A Start launches a session, which runs git and waits out the spawn floor, so it runs
//! on a connection beside the board's, under the Story's own work lock, with the board lock free.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use jiff::Timestamp;
use rusqlite::{params, Connection, OptionalExtension};

use super::batch::{self, LandingPort};
use super::lane;
use super::red_batch;
use super::rules::{plan, Action, Limits, PAUSED_REASON};
use super::shaping_lane;
use super::snapshot::{
    active_repos, any_live_grant, granted_ready_ids, load_snapshot_with, measure_packets,
};
use crate::domain::authority::AUTOPILOT_ACTOR_ID;
use crate::domain::run_ledger::{append_run, NewRun, RunKind, Subject};
use crate::domain::session_policy::park_story_for_failed_launch;
use crate::launch::{launch, Intent, LaunchPort, Launched, Mode, Refused};
use crate::notice::{Notice, Notices};
use crate::timestamp::now_rfc3339;

/// The verdict of a Skip row. The reason is its evidence.
const SKIPPED: &str = "skipped";

/// What the host gives a tick: the process-facing half of a launch, and the lock that keeps two
/// launches on one Story apart.
pub trait Host {
    /// A fresh launch port for one Start.
    fn launch_port(&self) -> impl LaunchPort;
    /// Run `work` holding the Story's work lock.
    fn with_story_lock<T>(&self, story_id: &str, work: impl FnOnce() -> T) -> T;
    /// The git, forge and command half of landing a Batch. A host that gives none lands nothing.
    fn landing_port(&self) -> Option<Box<dyn LandingPort + '_>> {
        None
    }
}

/// Run one action. A Start launches unattended, so Authority checks the grant there. A Skip writes
/// one Run ledger row for a Story and reason, and writes nothing when the Story's latest Skip row
/// already says it. A back-off stores nothing: the cap is worked out again on each tick.
pub fn apply_action(
    conn: &mut Connection,
    port: &mut impl LaunchPort,
    action: &Action,
) -> Result<Notices, String> {
    match action {
        Action::Start { story_id, .. } => start_unattended(conn, port, story_id),
        Action::Resume { story_id, .. } => resume_unattended(conn, port, story_id),
        Action::Skip { story_id, reason } => record_skip(conn, story_id, reason),
        Action::BackOff { .. } | Action::FormBatch { .. } | Action::LandAlone { .. } => {
            Ok(Notices::default())
        }
        Action::LeaveBatch {
            batch_id,
            story_id,
            reason,
            ..
        } => batch::leave_batch(conn, batch_id, story_id, reason),
        Action::LandSingly { story_id, .. } => batch::land_singly(conn, story_id),
    }
}

/// Start `story_id` unattended through Launch. The notices name the new session and the Story.
pub fn start_unattended(
    conn: &mut Connection,
    port: &mut impl LaunchPort,
    story_id: &str,
) -> Result<Notices, String> {
    launch_unattended_as(conn, port, story_id, Intent::Start { instruction: "" })
}

/// What a corrected Story's new session is told: the Correction's evidence is in its review comments.
const CORRECTION_NOTE: &str = "The Merge gate of your Batch went red because of this Story. Read the review comments, fix it and hand off again.";

/// Launch a new session of a Story a Correction sent back to Running.
pub fn resume_unattended(
    conn: &mut Connection,
    port: &mut impl LaunchPort,
    story_id: &str,
) -> Result<Notices, String> {
    launch_unattended_as(
        conn,
        port,
        story_id,
        Intent::Resume {
            note: CORRECTION_NOTE,
        },
    )
}

fn launch_unattended_as(
    conn: &mut Connection,
    port: &mut impl LaunchPort,
    story_id: &str,
    intent: Intent<'_>,
) -> Result<Notices, String> {
    let Launched(outcome) =
        launch(conn, port, story_id, intent, Mode::Unattended).map_err(|Refused(reason)| reason)?;
    let project_id = project_of_story(conn, story_id)?;
    let mut notices = Notices::one(Notice::new(&project_id, "session", &outcome.run_id));
    notices.push(Notice::new(&project_id, "story", story_id));
    Ok(notices)
}

/// Append a Skip row for `story_id` unless its latest Skip row already holds `reason`.
pub fn record_skip(conn: &Connection, story_id: &str, reason: &str) -> Result<Notices, String> {
    let latest: Option<String> = conn
        .query_row(
            "SELECT evidence_ref FROM run_ledger \
             WHERE subject_type = 'story' AND subject_id = ?1 AND kind = 'skip' \
             ORDER BY recorded_at DESC, id DESC LIMIT 1",
            params![story_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(e_string)?;
    if latest.as_deref() == Some(reason) {
        return Ok(Notices::default());
    }
    let project_id = project_of_story(conn, story_id)?;
    let at = now_rfc3339();
    append_run(
        conn,
        &NewRun {
            subject: Subject::Story(story_id),
            kind: RunKind::Skip,
            actor_id: AUTOPILOT_ACTOR_ID,
            head_sha: None,
            verdict: SKIPPED,
            evidence_ref: Some(reason),
            started_at: &at,
            ended_at: &at,
            check: None,
        },
    )
    .map_err(|e| format!("{e:#}"))?;
    Ok(Notices::one(Notice::new(&project_id, "story", story_id)))
}

/// Whether the Story's project is paused now: the Developer may pause between the plan's read and
/// the Start.
fn paused_since_the_plan(conn: &Connection, story_id: &str) -> Result<bool, String> {
    let project_id = project_of_story(conn, story_id)?;
    crate::domain::autopilot_pause::is_paused(conn, &project_id).map_err(|e| format!("{e:#}"))
}

fn e_string(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn project_of_story(conn: &Connection, story_id: &str) -> Result<String, String> {
    conn.query_row(
        "SELECT project_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )
    .map_err(e_string)
}

/// Lock the board for database work, or `None` (logged) when a panic poisoned it.
fn board(db: &Mutex<Connection>) -> Option<std::sync::MutexGuard<'_, Connection>> {
    match db.lock() {
        Ok(conn) => Some(conn),
        Err(_) => {
            eprintln!("autopilot: the board database lock was poisoned, skipping this tick");
            None
        }
    }
}

/// One pass of Autopilot: snapshot, plan, apply. It returns the notices of what it wrote. With no
/// live grant it plans nothing, and still watches the Landings it made: work in flight finishes.
pub fn tick(db: &Mutex<Connection>, host: &impl Host, limits: &Limits, now: Timestamp) -> Notices {
    let mut notices = Notices::default();
    let mut port = host.landing_port();

    // Phase zero: git is asked about each project's `origin` before the board lock is taken.
    // The lane command runs here too, for each Story In review whose diff it has not read.
    let mut remotes = HashMap::new();
    let mut lane_reads = Vec::new();
    let mut guesses = Vec::new();
    if let Some(port) = port.as_mut() {
        let (repos, candidates, guessing) = match board(db) {
            Some(conn) => (
                active_repos(&conn).unwrap_or_default(),
                lane::candidates(&conn).unwrap_or_else(|e| {
                    eprintln!("autopilot: failed to look for Stories to classify: {e:#}");
                    Vec::new()
                }),
                shaping_lane::candidates(&conn).unwrap_or_else(|e| {
                    eprintln!("autopilot: failed to look for Stories to guess: {e:#}");
                    Vec::new()
                }),
            ),
            None => return notices,
        };
        for (project_id, repo) in repos {
            if let Some(url) = port.remote_url(Path::new(&repo)) {
                remotes.insert(project_id, url);
            }
        }
        lane_reads = lane::read_lanes(port.as_mut(), candidates);
        guesses = shaping_lane::read_guesses(port.as_mut(), guessing);
    }

    // The Context packet of each granted Ready Story needs git, so it is measured here too.
    let facts = {
        let (ids, path) = match board(db) {
            Some(conn) => (
                granted_ready_ids(&conn).unwrap_or_default(),
                conn.path().map(str::to_string),
            ),
            None => return notices,
        };
        measure_packets(path.as_deref().unwrap_or_default(), &ids)
    };

    // Phase one, under the lock: the snapshot, the Landings to watch, and where the database file is.
    let (snapshot, watches, solos, path) = {
        let Some(mut conn) = board(db) else {
            return notices;
        };
        notices.extend(lane::store_lanes(&mut conn, lane_reads));
        notices.extend(shaping_lane::store_guesses(&mut conn, guesses));
        let granted = match any_live_grant(&conn) {
            Ok(granted) => granted,
            Err(e) => {
                eprintln!("autopilot: failed to look for a grant: {e:#}");
                return notices;
            }
        };
        let snapshot = if granted {
            match load_snapshot_with(&conn, &remotes, &facts) {
                Ok(snapshot) => Some(snapshot),
                Err(e) => {
                    eprintln!("autopilot: failed to read the board: {e:#}");
                    return notices;
                }
            }
        } else {
            None
        };
        let watches = if port.is_some() {
            batch::load_watches(&conn).unwrap_or_else(|e| {
                eprintln!("autopilot: failed to read the Landings: {e:#}");
                Vec::new()
            })
        } else {
            Vec::new()
        };
        let solos = if port.is_some() {
            batch::solo_forming(&conn).unwrap_or_default()
        } else {
            Vec::new()
        };
        (snapshot, watches, solos, conn.path().map(str::to_string))
    };

    let actions = snapshot
        .map(|snapshot| plan(&snapshot, now, limits))
        .unwrap_or_default();
    if actions.is_empty() && watches.is_empty() && solos.is_empty() {
        return notices;
    }

    // Phase two, under the lock again: the writes that touch only the database.
    let mut starts: Vec<(&str, bool)> = Vec::new();
    let mut lands = solos;
    let mut singles = Vec::new();
    {
        let Some(mut conn) = board(db) else {
            return notices;
        };
        for action in &actions {
            match action {
                Action::Start { story_id, .. } => starts.push((story_id.as_str(), false)),
                Action::Resume { story_id, .. } => starts.push((story_id.as_str(), true)),
                Action::BackOff {
                    project_id,
                    cap,
                    reason,
                } => eprintln!("autopilot: project {project_id} starts at most {cap}: {reason}"),
                Action::Skip { story_id, reason } => match record_skip(&conn, story_id, reason) {
                    Ok(written) => notices.extend(written),
                    Err(e) => eprintln!("autopilot: could not record a skip: {e}"),
                },
                Action::FormBatch { .. }
                | Action::LandSingly { .. }
                | Action::LeaveBatch { .. }
                | Action::LandAlone { .. }
                    if port.is_none() => {}
                Action::LeaveBatch {
                    batch_id,
                    story_id,
                    reason,
                    ..
                } => match batch::leave_batch(&mut conn, batch_id, story_id, reason) {
                    Ok(left) => notices.extend(left),
                    Err(e) => eprintln!("autopilot: could not take a Story out of its Batch: {e}"),
                },
                Action::LandAlone {
                    project_id,
                    story_id,
                } => match batch::join_solo_batch(&mut conn, project_id, story_id) {
                    Ok((id, joined)) => {
                        notices.extend(joined);
                        lands.push(id);
                    }
                    Err(e) => eprintln!("autopilot: could not open a Batch of one: {e}"),
                },
                Action::FormBatch {
                    project_id,
                    batch_id,
                    story_ids,
                    close,
                } => match batch::join_batch(&mut conn, project_id, batch_id.as_deref(), story_ids)
                {
                    Ok((id, joined)) => {
                        notices.extend(joined);
                        if *close {
                            lands.push(id);
                        }
                    }
                    Err(e) => eprintln!("autopilot: could not form a Batch: {e}"),
                },
                Action::LandSingly { story_id, .. } => singles.push(story_id.as_str()),
            }
        }
    }

    // The forge answers for each watched Landing with no connection in scope.
    let reads = match port.as_mut() {
        Some(port) => batch::read_watches(port.as_mut(), watches),
        None => Vec::new(),
    };

    // Phase three, with the lock free: launches, landings and the watch, on a connection beside the
    // board's.
    if starts.is_empty() && lands.is_empty() && singles.is_empty() && reads.is_empty() {
        return notices;
    }
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        eprintln!("autopilot: the board database has no file to open a second connection on");
        return notices;
    };
    let mut side = match Connection::open(&path)
        .map_err(anyhow::Error::from)
        .and_then(|c| crate::db::apply_pragmas(&c).map(|()| c))
    {
        Ok(conn) => conn,
        Err(e) => {
            eprintln!("autopilot: failed to open a connection beside the board: {e:#}");
            return notices;
        }
    };
    for (story_id, resume) in starts {
        let started = host.with_story_lock(story_id, || {
            if paused_since_the_plan(&side, story_id)? {
                return Ok(None);
            }
            if resume {
                resume_unattended(&mut side, &mut host.launch_port(), story_id).map(Some)
            } else {
                start_unattended(&mut side, &mut host.launch_port(), story_id).map(Some)
            }
        });
        match started {
            Ok(Some(written)) => notices.extend(written),
            Ok(None) => match record_skip(&side, story_id, PAUSED_REASON) {
                Ok(written) => notices.extend(written),
                Err(e) => eprintln!("autopilot: could not record a skip: {e}"),
            },
            Err(reason) => {
                eprintln!("autopilot: could not start Story {story_id}: {reason}");
                match park_story_for_failed_launch(&mut side, story_id, &reason) {
                    Ok(true) => {
                        if let Ok(project_id) = project_of_story(&side, story_id) {
                            notices.push(Notice::new(&project_id, "story", story_id));
                        }
                    }
                    Ok(false) => {}
                    Err(e) => eprintln!("autopilot: could not park Story {story_id}: {e:#}"),
                }
            }
        }
    }
    for story_id in singles {
        match batch::land_singly(&mut side, story_id) {
            Ok(written) => notices.extend(written),
            Err(reason) => {
                eprintln!("autopilot: could not land Story {story_id}: {reason}");
                if let Err(e) = record_skip(&side, story_id, &format!("could not land: {reason}")) {
                    eprintln!("autopilot: could not record a skip: {e}");
                }
            }
        }
    }
    if let Some(port) = port.as_mut() {
        for batch_id in lands {
            match batch::land_batch(&mut side, port.as_mut(), &batch_id) {
                Ok(written) => notices.extend(written),
                Err(e) => eprintln!("autopilot: could not land Batch {batch_id}: {e}"),
            }
        }
    }
    for (watch, read) in reads {
        let red = read.clone();
        match batch::apply_watch(&mut side, &watch, read) {
            Ok(written) => notices.extend(written),
            Err(e) => eprintln!(
                "autopilot: could not apply the request of {}: {e}",
                watch.branch
            ),
        }
        if let (Some(port), Ok(red)) = (port.as_mut(), red) {
            match red_batch::act_on_red(&mut side, port.as_mut(), &watch, &red) {
                Ok(written) => notices.extend(written),
                Err(e) => eprintln!(
                    "autopilot: could not act on the red gate of {}: {e}",
                    watch.branch
                ),
            }
        }
    }
    notices
}
