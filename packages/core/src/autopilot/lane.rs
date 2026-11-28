//! The landing check's Risk lane (decision #2098): a Story's lane is read again from its real diff,
//! through the project's lane command, before the plan looks at it.
//!
//! The read runs a process, so a tick takes [`candidates`] under the board lock, calls
//! [`read_lanes`] with the lock free, and takes the lock again for [`store_lanes`].

use std::path::Path;

use anyhow::Context;
use rusqlite::Connection;

use super::apply::record_skip;
use super::batch::{LandingPort, LaneRead};
use super::snapshot::checks_passed;
use crate::domain::run_ledger::handed_off_head;
use crate::domain::story_lane::{lane_settled, record_landing_lane};
use crate::domain::worktree::worktree_for_story;
use crate::notice::{Notice, Notices};

/// A Story In review whose lane the landing check has not read at its current head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub story_id: String,
    pub project_id: String,
    pub repo: String,
    pub base: String,
    pub head: String,
    pub command: String,
}

/// The Stories to classify: In review in a project with a lane command, granted, not prepare-only,
/// with their Checks passed, and not yet read at the head they last handed off.
pub fn candidates(conn: &Connection) -> anyhow::Result<Vec<Candidate>> {
    let rows: Vec<(String, String, String, String, String, bool, bool)> = conn
        .prepare(
            "SELECT s.id, s.project_id, p.repo_path, p.default_branch, p.lane_command, s.prepare_only, \
                    EXISTS (SELECT 1 FROM grants g WHERE g.epic_id = s.epic_id AND g.withdrawn_at IS NULL) \
             FROM stories s JOIN projects p ON p.id = s.project_id \
             WHERE s.state = 'in_review' AND p.status = 'active' AND p.lane_command IS NOT NULL \
             ORDER BY s.project_id, s.id",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the Stories to classify")?;
    let mut out = Vec::new();
    for (story_id, project_id, repo, default_branch, command, prepare_only, granted) in rows {
        if !granted || prepare_only || lane_settled(conn, &story_id)? {
            continue;
        }
        let Some(head) = handed_off_head(conn, &story_id)? else {
            continue;
        };
        if !checks_passed(conn, &story_id)? {
            continue;
        }
        let base = worktree_for_story(conn, &story_id)?.map_or(default_branch, |w| w.base_branch);
        out.push(Candidate {
            story_id,
            project_id,
            repo,
            base,
            head,
            command,
        });
    }
    Ok(out)
}

/// Ask the port about each candidate. The board lock must be free.
pub fn read_lanes(
    port: &mut dyn LandingPort,
    candidates: Vec<Candidate>,
) -> Vec<(Candidate, Result<LaneRead, String>)> {
    candidates
        .into_iter()
        .map(|c| {
            let read = port.read_lane(Path::new(&c.repo), &c.command, &c.base, &c.head);
            (c, read)
        })
        .collect()
}

/// Store each reading as Autopilot. A reading that failed, or that Authority refuses, leaves the
/// lane unsettled, so the Story lands nowhere until a later tick reads it, and a Skip row says why.
pub fn store_lanes(
    conn: &mut Connection,
    reads: Vec<(Candidate, Result<LaneRead, String>)>,
) -> Notices {
    let mut notices = Notices::default();
    for (candidate, read) in reads {
        let stored = read.and_then(|read| {
            record_landing_lane(
                conn,
                &candidate.story_id,
                read.lane,
                &read.rule,
                &candidate.head,
            )
            .map_err(|e| format!("{e:#}"))
        });
        let outcome = match stored {
            Ok(()) => Ok(Notices::default()),
            Err(reason) => record_skip(
                conn,
                &candidate.story_id,
                &format!("its Risk lane could not be read: {reason}"),
            ),
        };
        match outcome {
            Ok(written) => notices.extend(written),
            Err(e) => eprintln!(
                "autopilot: could not record the lane of Story {}: {e}",
                candidate.story_id
            ),
        }
        notices.push(Notice::new(
            &candidate.project_id,
            "story",
            &candidate.story_id,
        ));
    }
    notices
}
