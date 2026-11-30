//! Batches (ADR 51): Stories whose Checks passed join one forming Batch per project, and a
//! closed Batch lands as one Landing of its Stories through the project's route. Every act is
//! Autopilot's, so Authority checks the grant and each event carries its id.
//!
//! The work splits by what it touches. [`join_batch`] writes the board only. [`land_batch`] and
//! [`land_singly`] run git, the forge and the landing command, so a tick calls them with the board
//! lock free. [`load_watches`], [`read_watches`] and [`apply_watch`] are the landing tick's three
//! phases (ADR 0024). Git, the forge and the command sit behind [`LandingPort`], so a test fakes
//! each route.

use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use super::apply::record_skip;
use crate::domain::acceptance_criterion::{accept_criterion, criteria_for_story};
use crate::domain::authority::{require, Act, Record, AUTOPILOT_ACTOR_ID};
use crate::domain::issue_mirror_refs::landing_refs;
use crate::domain::landing::{read_settings, route_for, LandingMode, Route};
use crate::domain::run_ledger::{append_run, handed_off_head, NewRun, RunKind, Subject};
use crate::domain::story::{get_story, set_story_state_in_tx, Story, StoryState};
use crate::domain::story_lane::{landing_refusal, RiskLane};
use crate::domain::story_merge::{
    finish_merge, merge_story, new_adrs_of, MergeDone, MergeMethod, MergeOptions,
};
use crate::domain::worktree::worktree_for_story;
use crate::domain::{record_event, EventScope};
use crate::forge::{detect_forge, Forge, Gate, GateVerdict, Request, RequestState};
use crate::git;
use crate::ids::new_id;
use crate::notice::{Notice, Notices};
use crate::timestamp::now_rfc3339;

/// One Story of a Batch, as the Landing needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchStory {
    pub id: String,
    pub key: String,
    pub title: String,
    pub branch: String,
    /// The head the Story last handed off.
    pub head: String,
    pub worktree_path: String,
}

/// A closed Batch, ready for its route. `stories` are in landing order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPlan {
    pub batch_id: String,
    pub repo: PathBuf,
    pub base: String,
    /// The one branch the Stories are merged onto, in order, for the PR route.
    pub landing_branch: String,
    pub title: String,
    pub body: String,
    /// The auto-merge method of the project.
    pub method: String,
    pub stories: Vec<BatchStory>,
}

/// The pull request the PR route opened for the landing branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub url: String,
    /// The landing branch's head.
    pub head_sha: String,
    /// Auto-merge that could not be turned on: the request waits for a human.
    pub note: Option<String>,
}

/// What the landing command said. `hk adapter land` prints `{ pr, batch_record: { branch } }`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Commanded {
    /// The branch the command landed, when it says one.
    pub branch: Option<String>,
}

/// What the project's lane command said about a diff. `rule` is the command's own reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneRead {
    pub lane: RiskLane,
    pub rule: String,
}

/// What the forge says about a Landing's request and its Merge gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingRead {
    pub request: Option<Request>,
    pub gate: Gate,
}

/// The process-facing half of landing. No method may be called with the board lock held.
pub trait LandingPort {
    /// The URL of the repository's `origin`.
    fn remote_url(&mut self, repo: &Path) -> Option<String>;
    /// The PR route: merge the Stories onto `plan.landing_branch` in order, push it, and open one
    /// request with auto-merge.
    fn open_request(&mut self, forge: Forge, plan: &BatchPlan) -> Result<Opened, String>;
    /// The command route: run the project's landing command once, with every Story and its branch.
    fn run_command(&mut self, command: &str, plan: &BatchPlan) -> Result<Commanded, String>;
    /// The project's lane command on the diff `base...head`, run in `repo`. A host with no lane
    /// reader fails the read, so a project with a lane command lands nothing through it.
    fn read_lane(
        &mut self,
        _repo: &Path,
        _command: &str,
        _base: &str,
        _head: &str,
    ) -> Result<LaneRead, String> {
        Err("this host cannot read a Risk lane".to_string())
    }
    /// The project's lane command on a list of paths, run in `repo`: the guess Shaping makes from the
    /// paths a Story names. A host, or a command, that cannot classify paths fails the read.
    fn read_paths_lane(
        &mut self,
        _repo: &Path,
        _command: &str,
        _paths: &[String],
    ) -> Result<LaneRead, String> {
        Err("this host cannot classify paths".to_string())
    }
    /// The request for `branch` and its gate.
    fn read_landing(
        &mut self,
        forge: Forge,
        repo: &Path,
        branch: &str,
    ) -> Result<LandingRead, String>;
    /// The verdict the gate left as data for the request of `branch`. A forge with none gives
    /// `None`, and a red then splits the Batch.
    fn gate_verdict(&mut self, _forge: Forge, _repo: &Path, _branch: &str) -> Option<GateVerdict> {
        None
    }
    /// The files a Story changed on `base`, up to its `head`.
    fn story_paths(
        &mut self,
        _repo: &Path,
        _base: &str,
        _head: &str,
    ) -> Result<Vec<String>, String> {
        Err("this port cannot read a diff".to_string())
    }
    /// The path of the diff `base...head` that is one-way in every project (`ONE_WAY_PATHS`), if any.
    /// A port with no diff reader names none.
    fn one_way_path(
        &mut self,
        _repo: &Path,
        _base: &str,
        _head: &str,
    ) -> Result<Option<String>, String> {
        Ok(None)
    }
    /// Run the request's failed gate jobs again.
    fn rerun_gate(&mut self, _forge: Forge, _repo: &Path, _branch: &str) -> Result<(), String> {
        Err("this port cannot run a gate again".to_string())
    }
    /// Close the request of `branch` without merging it.
    fn close_request(&mut self, _forge: Forge, _repo: &Path, _branch: &str) -> Result<(), String> {
        Err("this port cannot close a request".to_string())
    }
}

fn e_string(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

/// Put `story_ids` on the project's forming Batch (`batch_id`, or a new one opened `now`), in order.
/// Returns the Batch's id. A Story that left In review, or is on a Batch already, is left out.
pub fn join_batch(
    conn: &mut Connection,
    project_id: &str,
    batch_id: Option<&str>,
    story_ids: &[String],
) -> Result<(String, Notices), String> {
    join(conn, project_id, batch_id, false, story_ids)
}

/// Put `story_id` on a Batch of its own, opened now, that is not the project's forming Batch: a wide
/// Story lands alone. The Batch lands at once, so it never waits for more Stories.
pub fn join_solo_batch(
    conn: &mut Connection,
    project_id: &str,
    story_id: &str,
) -> Result<(String, Notices), String> {
    join(conn, project_id, None, true, &[story_id.to_string()])
}

fn join(
    conn: &mut Connection,
    project_id: &str,
    batch_id: Option<&str>,
    solo: bool,
    story_ids: &[String],
) -> Result<(String, Notices), String> {
    let at = now_rfc3339();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(e_string)?;
    let id = match batch_id {
        Some(id) => id.to_string(),
        None => {
            let id = new_id();
            tx.execute(
                "INSERT INTO batches (id, project_id, state, opened_at, solo) VALUES (?1, ?2, 'forming', ?3, ?4)",
                params![id, project_id, at, solo],
            )
            .map_err(e_string)?;
            id
        }
    };
    let mut position: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM batch_stories WHERE batch_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(e_string)?;
    let mut notices = Notices::default();
    for story_id in story_ids {
        let joinable: bool = tx
            .query_row(
                "SELECT s.state = 'in_review' AND NOT EXISTS ( \
                    SELECT 1 FROM batch_stories bs JOIN batches b ON b.id = bs.batch_id \
                    WHERE bs.story_id = s.id AND b.state IN ('forming', 'relanding', 'landing')) \
                 FROM stories s WHERE s.id = ?1 AND s.project_id = ?2",
                params![story_id, project_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(e_string)?
            .unwrap_or(false);
        if !joinable {
            continue;
        }
        tx.execute(
            "INSERT INTO batch_stories (batch_id, story_id, position) VALUES (?1, ?2, ?3)",
            params![id, story_id, position],
        )
        .map_err(e_string)?;
        position += 1;
        notices.push(Notice::new(project_id, "story", story_id));
    }
    tx.commit().map_err(e_string)?;
    Ok((id, notices))
}

/// The solo Batches still forming: a tick that stopped between opening one and landing it.
pub fn solo_forming(conn: &Connection) -> anyhow::Result<Vec<String>> {
    conn.prepare(
        "SELECT id FROM batches WHERE state = 'forming' AND solo = 1 ORDER BY opened_at, id",
    )?
    .query_map([], |r| r.get(0))?
    .collect::<Result<_, _>>()
    .context("failed to read the Batches of one")
}

/// Take `story_id` out of the forming Batch `batch_id`, with a Skip row saying why. A forming Batch
/// left with no Story is removed, so the next Story to join opens a new one.
pub fn leave_batch(
    conn: &mut Connection,
    batch_id: &str,
    story_id: &str,
    reason: &str,
) -> Result<Notices, String> {
    let removed = conn
        .execute(
            "DELETE FROM batch_stories WHERE story_id = ?1 AND batch_id IN \
             (SELECT id FROM batches WHERE id = ?2 AND state = 'forming')",
            params![story_id, batch_id],
        )
        .map_err(e_string)?;
    if removed == 0 {
        return Ok(Notices::default());
    }
    conn.execute(
        "DELETE FROM batches WHERE id = ?1 AND state = 'forming' \
         AND NOT EXISTS (SELECT 1 FROM batch_stories WHERE batch_id = ?1)",
        params![batch_id],
    )
    .map_err(e_string)?;
    let mut notices = record_skip(conn, story_id, &format!("left its Batch: {reason}"))?;
    if let Some(story) = get_story(conn, story_id).map_err(e_string)? {
        notices.push(Notice::new(&story.project_id, "story", story_id));
    }
    Ok(notices)
}

/// Land one Story alone by local merge, as Autopilot: it accepts the criteria whose Checks passed,
/// then merges. A one-way Story is prepare-only and never lands here.
pub fn land_singly(conn: &mut Connection, story_id: &str) -> Result<Notices, String> {
    if let Some(reason) = landing_refusal(conn, story_id, true) {
        return Err(reason);
    }
    let story = get_story(conn, story_id)
        .map_err(e_string)?
        .ok_or_else(|| format!("Story {story_id:?} not found"))?;
    accept_passing_criteria(conn, story_id)?;
    merge_story(conn, AUTOPILOT_ACTOR_ID, story_id, MergeOptions::default()).map_err(e_string)?;
    let mut notices = Notices::one(Notice::new(&story.project_id, "story", story_id));
    notices.push(Notice::new(&story.project_id, "project", &story.project_id));
    Ok(notices)
}

/// Accept the criteria of the Story that are not accepted yet. Authority refuses a criterion whose
/// Check has no passing run of record.
fn accept_passing_criteria(conn: &mut Connection, story_id: &str) -> Result<(), String> {
    for criterion in criteria_for_story(conn, story_id).map_err(e_string)? {
        if criterion.accepted_by.is_none() {
            accept_criterion(conn, AUTOPILOT_ACTOR_ID, &criterion.id).map_err(e_string)?;
        }
    }
    Ok(())
}

/// Close the Batch and land it through the project's route. A Story that cannot land is dropped
/// from the Batch with a Skip row saying why. When the route fails, the Batch is `failed` and
/// every Story stays In review.
pub fn land_batch(
    conn: &mut Connection,
    port: &mut dyn LandingPort,
    batch_id: &str,
) -> Result<Notices, String> {
    let (project_id, solo): (String, bool) = conn
        .query_row(
            "SELECT project_id, solo FROM batches WHERE id = ?1 AND state IN ('forming', 'relanding')",
            params![batch_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(e_string)?;
    let mut notices = Notices::one(Notice::new(&project_id, "project", &project_id));
    let stories = admit(conn, batch_id, solo, &mut notices)?;
    if stories.is_empty() {
        fail_batch(conn, batch_id, "no Story of the Batch could land")?;
        return Ok(notices);
    }
    match land(conn, port, batch_id, &project_id, &stories, &mut notices) {
        Ok(()) => Ok(notices),
        Err(reason) => {
            for story in &stories {
                record_skip(
                    conn,
                    &story.id,
                    &format!("its Batch did not land: {reason}"),
                )?;
                notices.push(Notice::new(&project_id, "story", &story.id));
            }
            fail_batch(conn, batch_id, &reason)?;
            Ok(notices)
        }
    }
}

pub(super) fn fail_batch(conn: &Connection, batch_id: &str, note: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE batches SET state = 'failed', closed_at = ?1, note = ?2 WHERE id = ?3",
        params![now_rfc3339(), note, batch_id],
    )
    .map_err(e_string)?;
    Ok(())
}

/// The Stories of the Batch that may land now, in order. The rest leave the Batch.
fn admit(
    conn: &mut Connection,
    batch_id: &str,
    solo: bool,
    notices: &mut Notices,
) -> Result<Vec<BatchStory>, String> {
    let member_ids: Vec<String> = conn
        .prepare("SELECT story_id FROM batch_stories WHERE batch_id = ?1 ORDER BY position")
        .map_err(e_string)?
        .query_map(params![batch_id], |r| r.get(0))
        .map_err(e_string)?
        .collect::<Result<_, _>>()
        .map_err(e_string)?;
    let mut admitted = Vec::new();
    for id in member_ids {
        match admit_story(conn, &id, solo) {
            Ok(story) => admitted.push(story),
            Err(reason) => {
                conn.execute(
                    "DELETE FROM batch_stories WHERE batch_id = ?1 AND story_id = ?2",
                    params![batch_id, id],
                )
                .map_err(e_string)?;
                record_skip(conn, &id, &format!("left its Batch: {reason}"))?;
                if let Some(story) = get_story(conn, &id).map_err(e_string)? {
                    notices.push(Notice::new(&story.project_id, "story", &id));
                }
            }
        }
    }
    Ok(admitted)
}

fn admit_story(conn: &mut Connection, story_id: &str, solo: bool) -> Result<BatchStory, String> {
    let story = get_story(conn, story_id)
        .map_err(e_string)?
        .ok_or("the Story is gone")?;
    if story.state != StoryState::InReview.as_str() {
        return Err(format!("it is {}", story.state.replace('_', " ")));
    }
    require(
        conn,
        AUTOPILOT_ACTOR_ID,
        Act::Merge,
        Record::Story(story_id),
    )
    .map_err(e_string)?;
    if let Some(reason) = landing_refusal(conn, story_id, solo) {
        return Err(reason);
    }
    accept_passing_criteria(conn, story_id)?;
    let worktree = worktree_for_story(conn, story_id)
        .map_err(e_string)?
        .ok_or("it has no worktree")?;
    let head = handed_off_head(conn, story_id)
        .map_err(e_string)?
        .ok_or("it never handed off")?;
    Ok(BatchStory {
        id: story.id,
        key: story.key,
        title: story.title,
        branch: worktree.branch,
        head,
        worktree_path: worktree.path,
    })
}

fn request_body(
    conn: &Connection,
    project_id: &str,
    stories: &[BatchStory],
) -> anyhow::Result<String> {
    let ids: Vec<&str> = stories.iter().map(|s| s.id.as_str()).collect();
    let mut lines: Vec<String> = stories
        .iter()
        .map(|s| format!("- {}: {}", s.key, s.title))
        .collect();
    let refs = landing_refs(conn, project_id, &ids)?;
    if !refs.is_empty() {
        lines.push(String::new());
        lines.extend(refs);
    }
    Ok(lines.join("\n"))
}

fn land(
    conn: &mut Connection,
    port: &mut dyn LandingPort,
    batch_id: &str,
    project_id: &str,
    stories: &[BatchStory],
    notices: &mut Notices,
) -> Result<(), String> {
    let (repo, base): (String, String) = conn
        .query_row(
            "SELECT repo_path, default_branch FROM projects WHERE id = ?1",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(e_string)?;
    let base = worktree_for_story(conn, &stories[0].id)
        .map_err(e_string)?
        .map_or(base, |w| w.base_branch);
    let settings = read_settings(conn, project_id).map_err(e_string)?;
    let remote_url = port.remote_url(Path::new(&repo));
    let route = route_for(&settings, remote_url.as_deref()).map_err(e_string)?;
    let keys: Vec<&str> = stories.iter().map(|s| s.key.as_str()).collect();
    let plan = BatchPlan {
        batch_id: batch_id.to_string(),
        repo: PathBuf::from(&repo),
        base,
        landing_branch: format!("flywheel/batch-{}", batch_id.to_ascii_lowercase()),
        title: format!("Batch: {}", keys.join(", ")),
        body: request_body(conn, project_id, stories).map_err(e_string)?,
        method: settings.method.clone(),
        stories: stories.to_vec(),
    };
    match route {
        Route::Local => {
            for story in stories {
                notices.extend(land_singly(conn, &story.id)?);
            }
            conn.execute(
                "UPDATE batches SET state = 'landed', closed_at = ?1 WHERE id = ?2",
                params![now_rfc3339(), batch_id],
            )
            .map_err(e_string)?;
            Ok(())
        }
        Route::Request(forge) => {
            let opened = port.open_request(forge, &plan)?;
            record_landing(
                conn,
                &plan,
                LandingMode::PullRequest,
                Some(forge),
                &plan.landing_branch,
                &opened.head_sha,
                Some(&opened.url),
                opened.note.as_deref(),
                notices,
            )
        }
        Route::Command(command) => {
            let commanded = port.run_command(&command, &plan)?;
            let forge = settings
                .forge
                .or_else(|| remote_url.as_deref().and_then(detect_forge));
            let branch = commanded
                .branch
                .unwrap_or_else(|| plan.landing_branch.clone());
            let head = stories.last().map(|s| s.head.clone()).unwrap_or_default();
            record_landing(
                conn,
                &plan,
                LandingMode::Command,
                forge,
                &branch,
                &head,
                None,
                None,
                notices,
            )?;
            if forge.is_none() {
                // Nothing to ask: the command is trusted to have landed.
                let tip = git::rev_parse_commit(&plan.repo, &format!("refs/heads/{}", plan.base))
                    .unwrap_or(head);
                complete_batch(conn, batch_id, &plan.repo, &plan.base, &tip, None, notices)
                    .map_err(e_string)?;
            }
            Ok(())
        }
    }
}

/// One board transaction: the Landing, its Stories in order, each Story In review to Landing, and
/// the Batch to `landing`.
#[allow(clippy::too_many_arguments)]
fn record_landing(
    conn: &mut Connection,
    plan: &BatchPlan,
    mode: LandingMode,
    forge: Option<Forge>,
    branch: &str,
    head: &str,
    request_url: Option<&str>,
    note: Option<&str>,
    notices: &mut Notices,
) -> Result<(), String> {
    let at = now_rfc3339();
    let project_id: String = conn
        .query_row(
            "SELECT project_id FROM batches WHERE id = ?1",
            params![plan.batch_id],
            |r| r.get(0),
        )
        .map_err(e_string)?;
    let landing_id = new_id();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(e_string)?;
    // A Story whose earlier request closed still holds its old Landing row.
    for story in &plan.stories {
        tx.execute(
            "DELETE FROM landing_stories WHERE story_id = ?1",
            params![story.id],
        )
        .map_err(e_string)?;
    }
    tx.execute(
        "INSERT INTO landings (id, project_id, mode, forge, branch, base_branch, head_sha, request_url, request_state, note, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
        params![
            landing_id,
            project_id,
            mode.as_str(),
            forge.map(Forge::as_str),
            branch,
            plan.base,
            head,
            request_url,
            if request_url.is_some() { "open" } else { "unknown" },
            note,
            at
        ],
    )
    .map_err(e_string)?;
    for (position, story) in plan.stories.iter().enumerate() {
        tx.execute(
            "INSERT INTO landing_stories (landing_id, story_id, position) VALUES (?1, ?2, ?3)",
            params![landing_id, story.id, position as i64],
        )
        .map_err(e_string)?;
        set_story_state_in_tx(&tx, AUTOPILOT_ACTOR_ID, &story.id, StoryState::Landing)
            .map_err(e_string)?;
        let epic_id: String = tx
            .query_row(
                "SELECT epic_id FROM stories WHERE id = ?1",
                params![story.id],
                |r| r.get(0),
            )
            .map_err(e_string)?;
        record_event(
            &tx,
            &project_id,
            "story",
            &story.id,
            EventScope {
                story_id: Some(&story.id),
                epic_id: Some(&epic_id),
            },
            AUTOPILOT_ACTOR_ID,
            "story.landing",
            &serde_json::json!({
                "mode": mode.as_str(),
                "forge": forge.map(Forge::as_str),
                "branch": branch,
                "base_branch": plan.base,
                "request_url": request_url,
                "batch_id": plan.batch_id,
                "label": format!("{} is landing in a Batch of {}", story.key, plan.stories.len()),
            }),
            &at,
        )
        .map_err(e_string)?;
        notices.push(Notice::new(&project_id, "story", &story.id));
    }
    tx.execute(
        "UPDATE batches SET state = 'landing', closed_at = ?1, landing_id = ?2 WHERE id = ?3",
        params![at, landing_id, plan.batch_id],
    )
    .map_err(e_string)?;
    tx.commit().map_err(e_string)
}

/// A Landing the landing tick has to ask the forge about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    pub batch_id: String,
    pub landing_id: String,
    pub project_id: String,
    pub repo: PathBuf,
    pub branch: String,
    pub forge: Forge,
}

/// Phase one, database only: the Landings of Batches that wait for their request.
pub fn load_watches(conn: &Connection) -> anyhow::Result<Vec<Watch>> {
    let mut stmt = conn.prepare(
        "SELECT b.id, l.id, l.project_id, p.repo_path, l.branch, l.forge \
         FROM batches b JOIN landings l ON l.id = b.landing_id JOIN projects p ON p.id = l.project_id \
         WHERE b.state = 'landing' AND l.forge IS NOT NULL ORDER BY b.opened_at, b.id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(batch_id, landing_id, project_id, repo, branch, forge)| {
            Some(Watch {
                batch_id,
                landing_id,
                project_id,
                repo: PathBuf::from(repo),
                branch,
                forge: Forge::parse(&forge)?,
            })
        })
        .collect())
}

/// Phase two, no connection: ask the forge about each Landing.
pub fn read_watches(
    port: &mut dyn LandingPort,
    watches: Vec<Watch>,
) -> Vec<(Watch, Result<LandingRead, String>)> {
    watches
        .into_iter()
        .map(|w| {
            let read = port.read_landing(w.forge, &w.repo, &w.branch);
            (w, read)
        })
        .collect()
}

/// The verdict of a Merge gate row.
const GATE_RED: &str = "red";

/// Phase three: act on the forge's answer. A merged request marks every Story of the Landing Merged,
/// as Autopilot. A red Merge gate is written to the Run ledger, and nothing else changes: what to do
/// on red is `red_batch`'s. A closed request returns its Stories to In review. A forge that cannot be read, or a request still open and green or
/// pending, writes nothing.
pub fn apply_watch(
    conn: &mut Connection,
    watch: &Watch,
    read: Result<LandingRead, String>,
) -> Result<Notices, String> {
    let read = match read {
        Ok(read) => read,
        Err(e) => {
            eprintln!(
                "autopilot: could not read the request of {}: {e}",
                watch.branch
            );
            return Ok(Notices::default());
        }
    };
    let Some(request) = read.request else {
        return Ok(Notices::default());
    };
    let mut notices = Notices::default();
    match request.state {
        RequestState::Merged => {
            let base: String = conn
                .query_row(
                    "SELECT base_branch FROM landings WHERE id = ?1",
                    params![watch.landing_id],
                    |r| r.get(0),
                )
                .map_err(e_string)?;
            let tip = request.merge_commit.clone().unwrap_or_default();
            conn.execute(
                "UPDATE landings SET request_url = ?1 WHERE id = ?2",
                params![request.url, watch.landing_id],
            )
            .map_err(e_string)?;
            complete_batch(
                conn,
                &watch.batch_id,
                &watch.repo,
                &base,
                &tip,
                Some(&request.url),
                &mut notices,
            )
            .map_err(e_string)?;
        }
        RequestState::Open => {
            if let Gate::Red(evidence) = &read.gate {
                record_red(conn, watch, evidence, &mut notices)?;
            }
        }
        RequestState::Closed => close_batch(conn, watch, &request.url, &mut notices)?,
    }
    Ok(notices)
}

/// A request closed, not merged: nobody landed the Stories and nobody is going to. Each goes back to
/// In review, the Batch is `closed` and the Landing says so, and a Skip row says Autopilot does not
/// land the Story again, so the Developer decides.
fn close_batch(
    conn: &mut Connection,
    watch: &Watch,
    url: &str,
    notices: &mut Notices,
) -> Result<(), String> {
    let reason =
        format!("its request {url} was closed and not merged: Autopilot does not land it again");
    let ids: Vec<String> = conn
        .prepare(
            "SELECT bs.story_id FROM batch_stories bs JOIN stories s ON s.id = bs.story_id \
             WHERE bs.batch_id = ?1 AND s.state = 'landing' ORDER BY bs.position",
        )
        .map_err(e_string)?
        .query_map(params![watch.batch_id], |r| r.get(0))
        .map_err(e_string)?
        .collect::<Result<_, _>>()
        .map_err(e_string)?;
    let at = now_rfc3339();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(e_string)?;
    for id in &ids {
        set_story_state_in_tx(&tx, AUTOPILOT_ACTOR_ID, id, StoryState::InReview)
            .map_err(e_string)?;
    }
    tx.execute(
        "UPDATE batches SET state = 'closed', closed_at = ?1, note = ?2 WHERE id = ?3",
        params![at, reason, watch.batch_id],
    )
    .map_err(e_string)?;
    tx.execute(
        "UPDATE landings SET request_state = 'closed', updated_at = ?1 WHERE id = ?2",
        params![at, watch.landing_id],
    )
    .map_err(e_string)?;
    tx.commit().map_err(e_string)?;
    for id in ids {
        record_skip(conn, &id, &reason)?;
        notices.push(Notice::new(&watch.project_id, "story", &id));
    }
    notices.push(Notice::new(&watch.project_id, "project", &watch.project_id));
    Ok(())
}

/// One Merge gate row per Landing and evidence: a gate that stays red writes nothing more.
fn record_red(
    conn: &Connection,
    watch: &Watch,
    evidence: &str,
    notices: &mut Notices,
) -> Result<(), String> {
    let latest: Option<String> = conn
        .query_row(
            "SELECT evidence_ref FROM run_ledger \
             WHERE subject_type = 'landing' AND subject_id = ?1 AND kind = 'merge_gate' \
             ORDER BY recorded_at DESC, id DESC LIMIT 1",
            params![watch.landing_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(e_string)?;
    if latest.as_deref() == Some(evidence) {
        return Ok(());
    }
    let head: String = conn
        .query_row(
            "SELECT head_sha FROM landings WHERE id = ?1",
            params![watch.landing_id],
            |r| r.get(0),
        )
        .map_err(e_string)?;
    let at = now_rfc3339();
    append_run(
        conn,
        &NewRun {
            subject: Subject::Landing(&watch.landing_id),
            kind: RunKind::MergeGate,
            actor_id: AUTOPILOT_ACTOR_ID,
            head_sha: Some(&head),
            verdict: GATE_RED,
            evidence_ref: Some(evidence),
            started_at: &at,
            ended_at: &at,
            check: None,
        },
    )
    .map_err(e_string)?;
    notices.push(Notice::new(&watch.project_id, "project", &watch.project_id));
    Ok(())
}

/// Every Story of the Batch that still Lands becomes Merged, as Autopilot, in landing order, and
/// the Batch is `landed`. `merge_commit` is the forge's own commit when it names one.
fn complete_batch(
    conn: &mut Connection,
    batch_id: &str,
    repo: &Path,
    base: &str,
    merge_commit: &str,
    request_url: Option<&str>,
    notices: &mut Notices,
) -> anyhow::Result<()> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT bs.story_id FROM batch_stories bs JOIN stories s ON s.id = bs.story_id \
             WHERE bs.batch_id = ?1 AND s.state = 'landing' ORDER BY bs.position",
        )?
        .query_map(params![batch_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        let story = get_story(conn, &id)?.context("a Batch Story is gone")?;
        merge_one(conn, &story, repo, base, merge_commit, request_url)?;
        notices.push(Notice::new(&story.project_id, "story", &id));
    }
    conn.execute(
        "UPDATE batches SET state = 'landed' WHERE id = ?1",
        params![batch_id],
    )?;
    Ok(())
}

fn merge_one(
    conn: &mut Connection,
    story: &Story,
    repo: &Path,
    base: &str,
    merge_commit: &str,
    request_url: Option<&str>,
) -> anyhow::Result<()> {
    let worktree = worktree_for_story(conn, &story.id)?
        .with_context(|| format!("{} has no worktree record to clean up", story.key))?;
    let head = handed_off_head(conn, &story.id)?
        .with_context(|| format!("{} never handed off", story.key))?;
    let base_tip =
        git::rev_parse_commit(repo, &format!("refs/heads/{base}")).unwrap_or_else(|_| head.clone());
    let new_adrs = new_adrs_of(conn, story, repo, &base_tip, &head).unwrap_or_default();
    let method = if request_url.is_some() {
        MergeMethod::PullRequest
    } else {
        MergeMethod::Command
    };
    finish_merge(
        conn,
        AUTOPILOT_ACTOR_ID,
        MergeDone {
            story,
            worktree: &worktree,
            repo,
            head: &head,
            base,
            merge_commit: if merge_commit.is_empty() {
                head.clone()
            } else {
                merge_commit.to_string()
            },
            method,
            overridden: Vec::new(),
            diff: None,
            new_adrs,
        },
    )?;
    Ok(())
}
