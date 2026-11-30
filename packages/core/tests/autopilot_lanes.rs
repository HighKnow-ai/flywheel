//! Risk lanes at landing (decision #2098): the lane is read again from the Story's real diff through
//! the project's lane command, a wide Story lands alone, and a one-way Story is prepare-only. The
//! lane command sits behind `LandingPort::read_lane`; here a fake answers by the head it is asked
//! about.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{tick, Host};
use flywheel_core::autopilot::batch::{
    join_batch, BatchPlan, Commanded, LandingPort, LandingRead, LaneRead, Opened,
};
use flywheel_core::autopilot::lane;
use flywheel_core::autopilot::rules::{
    plan, Action, FormingBatch, LandingKind, Limits, ProjectView, RiskLane, Snapshot, StoryView,
};
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::{grant_epic, withdraw_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::handoff::hand_off;
use flywheel_core::domain::session::{agent_actor_id, close_session, start_session, SessionStatus};
use flywheel_core::domain::story::{get_story, set_story_state, StoryState};
use flywheel_core::domain::story_lane::{
    record_landing_lane, set_lane_command, story_lane, LaneSource,
};
use flywheel_core::domain::task::{add_task, set_task_state, TaskState};
use flywheel_core::domain::worktree::ensure_worktree;
use flywheel_core::forge::Forge;
use flywheel_core::launch::LaunchPort;
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;
use tempfile::TempDir;

const GITHUB: &str = "https://github.com/acme/app.git";
const LANE_COMMAND: &str = "hk adapter lane";

fn now() -> Timestamp {
    "2026-11-28T12:00:00Z".parse().unwrap()
}

fn in_review(id: &str, lane: Option<RiskLane>) -> StoryView {
    StoryView {
        id: id.to_string(),
        state: StoryState::InReview,
        granted: true,
        prepare_only: false,
        blocked: None,
        lane,
        corrected: false,
        landable: true,
    }
}

fn project(landing: LandingKind, forming: Option<&[&str]>, stories: Vec<StoryView>) -> Snapshot {
    Snapshot {
        projects: vec![ProjectView {
            id: "p".to_string(),
            running_unattended: 0,
            paused: false,
            limits: Vec::new(),
            stories,
            landing,
            forming: forming.map(|ids| FormingBatch {
                id: "b".to_string(),
                opened_at: now(),
                story_ids: ids.iter().map(|s| s.to_string()).collect(),
            }),
        }],
        last_served_project: None,
    }
}

fn landing(actions: Vec<Action>) -> Vec<Action> {
    actions
        .into_iter()
        .filter(|a| {
            matches!(
                a,
                Action::FormBatch { .. }
                    | Action::LeaveBatch { .. }
                    | Action::LandAlone { .. }
                    | Action::LandSingly { .. }
            )
        })
        .collect()
}

fn form(ids: &[&str], close: bool) -> Action {
    Action::FormBatch {
        project_id: "p".to_string(),
        batch_id: None,
        story_ids: ids.iter().map(|s| s.to_string()).collect(),
        close,
    }
}

fn alone(id: &str) -> Action {
    Action::LandAlone {
        project_id: "p".to_string(),
        story_id: id.to_string(),
    }
}

#[test]
fn plan_lands_a_wide_story_alone_and_batches_the_contained_one() {
    let snapshot = project(
        LandingKind::Batch,
        None,
        vec![
            in_review("a", Some(RiskLane::Contained)),
            in_review("w", Some(RiskLane::Wide)),
            in_review("c", None),
        ],
    );
    let actions = landing(plan(&snapshot, now(), &Limits::default()));
    assert_eq!(actions, [alone("w"), form(&["a", "c"], false)]);
}

#[test]
fn plan_never_lands_a_one_way_story() {
    let snapshot = project(
        LandingKind::Batch,
        None,
        vec![in_review("o", Some(RiskLane::OneWay))],
    );
    assert_eq!(landing(plan(&snapshot, now(), &Limits::default())), []);
    let single = project(
        LandingKind::Single,
        None,
        vec![in_review("o", Some(RiskLane::OneWay))],
    );
    assert_eq!(landing(plan(&single, now(), &Limits::default())), []);
}

#[test]
fn plan_lands_a_wide_story_by_itself_in_a_project_with_no_route_for_batches() {
    let snapshot = project(
        LandingKind::Single,
        None,
        vec![in_review("w", Some(RiskLane::Wide))],
    );
    assert_eq!(
        landing(plan(&snapshot, now(), &Limits::default())),
        [Action::LandSingly {
            project_id: "p".to_string(),
            story_id: "w".to_string()
        }]
    );
}

#[test]
fn plan_takes_a_story_that_turned_wide_or_one_way_out_of_its_forming_batch() {
    let snapshot = project(
        LandingKind::Batch,
        Some(&["a", "w", "o"]),
        vec![
            in_review("a", Some(RiskLane::Contained)),
            in_review("w", Some(RiskLane::Wide)),
            in_review("o", Some(RiskLane::OneWay)),
        ],
    );
    let limits = Limits {
        batch_wait: SignedDuration::from_mins(10),
        ..Limits::default()
    };
    let later = now() + SignedDuration::from_mins(11);
    let leave = |id: &str, reason: &str| Action::LeaveBatch {
        project_id: "p".to_string(),
        batch_id: "b".to_string(),
        story_id: id.to_string(),
        reason: reason.to_string(),
    };
    let actions = landing(plan(&snapshot, later, &limits));
    assert_eq!(
        actions,
        [
            leave("w", "its Risk lane is wide: it lands alone"),
            leave(
                "o",
                "its Risk lane is one-way: it waits for the Developer's Merge"
            ),
            alone("w"),
            Action::FormBatch {
                project_id: "p".to_string(),
                batch_id: Some("b".to_string()),
                story_ids: Vec::new(),
                close: true
            },
        ]
    );
}

#[derive(Clone, Default)]
struct FakePort {
    calls: Arc<Mutex<Vec<String>>>,
    lanes: Arc<Mutex<HashMap<String, Result<LaneRead, String>>>>,
    reads: Arc<Mutex<Vec<String>>>,
    one_way: Arc<Mutex<HashMap<String, String>>>,
    diffs: Arc<Mutex<Vec<String>>>,
    diff_errors: Arc<Mutex<HashMap<String, String>>>,
    board: Arc<Mutex<Option<Arc<Mutex<Connection>>>>>,
    lock_was_free: Arc<AtomicBool>,
}

impl FakePort {
    fn answer(&self, head: &str, lane: RiskLane, rule: &str) {
        self.lanes.lock().unwrap().insert(
            head.to_string(),
            Ok(LaneRead {
                lane,
                rule: rule.to_string(),
            }),
        );
    }

    fn touch_one_way_path(&self, head: &str, path: &str) {
        self.one_way
            .lock()
            .unwrap()
            .insert(head.to_string(), path.to_string());
    }

    fn fail_diff(&self, head: &str, why: &str) {
        self.diff_errors
            .lock()
            .unwrap()
            .insert(head.to_string(), why.to_string());
    }

    fn fail(&self, head: &str, why: &str) {
        self.lanes
            .lock()
            .unwrap()
            .insert(head.to_string(), Err(why.to_string()));
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl LandingPort for FakePort {
    fn remote_url(&mut self, _repo: &Path) -> Option<String> {
        Some(GITHUB.to_string())
    }

    fn open_request(&mut self, _forge: Forge, plan: &BatchPlan) -> Result<Opened, String> {
        let keys: Vec<&str> = plan.stories.iter().map(|s| s.key.as_str()).collect();
        self.calls
            .lock()
            .unwrap()
            .push(format!("open_request {}", keys.join(",")));
        Ok(Opened {
            url: "https://github.com/acme/app/pull/9".to_string(),
            head_sha: "a".repeat(40),
            note: None,
        })
    }

    fn run_command(&mut self, _command: &str, _plan: &BatchPlan) -> Result<Commanded, String> {
        Err("no command".to_string())
    }

    fn read_lane(
        &mut self,
        _repo: &Path,
        command: &str,
        base: &str,
        head: &str,
    ) -> Result<LaneRead, String> {
        assert_eq!(command, LANE_COMMAND);
        assert_eq!(base, "main");
        self.reads.lock().unwrap().push(head.to_string());
        if let Some(db) = self.board.lock().unwrap().as_ref() {
            self.lock_was_free
                .store(db.try_lock().is_ok(), Ordering::SeqCst);
        }
        self.lanes
            .lock()
            .unwrap()
            .get(head)
            .cloned()
            .unwrap_or_else(|| Err("no answer".to_string()))
    }

    fn one_way_path(&mut self, _: &Path, _: &str, head: &str) -> Result<Option<String>, String> {
        self.diffs.lock().unwrap().push(head.to_string());
        if let Some(why) = self.diff_errors.lock().unwrap().get(head) {
            return Err(why.clone());
        }
        Ok(self.one_way.lock().unwrap().get(head).cloned())
    }

    fn read_landing(
        &mut self,
        _forge: Forge,
        _repo: &Path,
        _branch: &str,
    ) -> Result<LandingRead, String> {
        Err("not asked".to_string())
    }
}

struct NoLaunch;

impl LaunchPort for NoLaunch {
    fn find_claude(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resolve_env(
        &mut self,
        _conn: &Connection,
        _project_id: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        Ok(Default::default())
    }

    fn merge_shim(
        &mut self,
        _env: &mut HashMap<String, String>,
        _run_id: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn send(&mut self, _repo_path: &str, _request: &serde_json::Value) -> Result<(), String> {
        Ok(())
    }
}

struct FakeHost(FakePort);

impl Host for FakeHost {
    fn launch_port(&self) -> impl LaunchPort {
        NoLaunch
    }

    fn with_story_lock<T>(&self, _story_id: &str, work: impl FnOnce() -> T) -> T {
        work()
    }

    fn landing_port(&self) -> Option<Box<dyn LandingPort + '_>> {
        Some(Box::new(self.0.clone()))
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@flywheel.test"])
        .args(args)
        .output()
        .expect("git should spawn");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Board {
    conn: Connection,
    human: String,
    project_id: String,
    _repo: TempDir,
    ids: Vec<String>,
    keys: Vec<String>,
    heads: Vec<String>,
}

/// `n` Stories In review whose Checks passed, each in a granted Epic of its own, each with its own
/// commit, in a project whose lane command is `hk adapter lane`.
fn board(n: usize) -> Board {
    let (mut conn, human, project, repo) = seeded_git_project();
    let (mut ids, mut keys, mut heads) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..n {
        let story = new_story(&mut conn, &project.id, &human, &format!("Story {i}"));
        let criterion = create_criterion(&mut conn, &human, &story.id, "It works.").unwrap();
        set_check(&mut conn, &human, &criterion.id, "true", None).unwrap();
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        set_story_state(&mut conn, &human, &story.id, StoryState::Running).unwrap();
        let wt = ensure_worktree(&mut conn, &story.id, &human).unwrap();
        let worktree = PathBuf::from(&wt.path);
        let session = start_session(&mut conn, &story.id, "acceptEdits", &human).unwrap();
        let agent = agent_actor_id(&conn).unwrap();
        let task = add_task(&mut conn, &agent, &story.id, "Write it").unwrap();
        set_task_state(&mut conn, &agent, &task.id, TaskState::Done, None).unwrap();
        std::fs::write(worktree.join(format!("file-{i}.txt")), format!("{i}\n")).unwrap();
        git(&worktree, &["add", "."]);
        git(&worktree, &["commit", "-q", "-m", &format!("Story {i}")]);
        hand_off(&mut conn, &session.id, "Done.", "").unwrap();
        close_session(
            &mut conn,
            &session.id,
            SessionStatus::Completed,
            None,
            None,
            None,
        )
        .unwrap();
        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        heads.push(git(&worktree, &["rev-parse", "HEAD"]));
        ids.push(story.id.clone());
        keys.push(story.key.clone());
    }
    set_lane_command(&mut conn, &human, &project.id, Some(LANE_COMMAND)).unwrap();
    Board {
        conn,
        human,
        project_id: project.id,
        _repo: repo,
        ids,
        keys,
        heads,
    }
}

fn state(conn: &Connection, id: &str) -> String {
    get_story(conn, id).unwrap().unwrap().state
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn tick_with(b: Board, port: &FakePort, limits: &Limits, at: Timestamp) -> Arc<Mutex<Connection>> {
    let db = Arc::new(Mutex::new(b.conn));
    *port.board.lock().unwrap() = Some(db.clone());
    tick(&db, &FakeHost(port.clone()), limits, at);
    db
}

#[test]
fn a_story_the_adapter_calls_wide_lands_alone_and_a_one_way_one_never_lands() {
    with_scratch_worktree_root(|_| {
        let b = board(3);
        let (ids, keys, heads) = (b.ids.clone(), b.keys.clone(), b.heads.clone());
        let port = FakePort::default();
        port.answer(&heads[0], RiskLane::Contained, "no rule matched");
        port.answer(&heads[1], RiskLane::Wide, "packages/core/**");
        port.answer(&heads[2], RiskLane::OneWay, "decided path");
        let limits = Limits {
            batch_size: 1,
            ..Limits::default()
        };

        let db = tick_with(b, &port, &limits, Timestamp::now());

        let mut calls = port.calls();
        calls.sort();
        let mut expected = vec![
            format!("open_request {}", keys[0]),
            format!("open_request {}", keys[1]),
        ];
        expected.sort();
        assert_eq!(calls, expected);
        let conn = db.lock().unwrap();
        assert_eq!(state(&conn, &ids[0]), "landing");
        assert_eq!(state(&conn, &ids[1]), "landing");
        assert_eq!(state(&conn, &ids[2]), "in_review");
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM landings"), 2);
        let one_way = story_lane(&conn, &ids[2]).unwrap().unwrap();
        assert_eq!(one_way.lane, RiskLane::OneWay);
        assert_eq!(one_way.source, LaneSource::Landing);
        assert_eq!(one_way.head_sha.as_deref(), Some(heads[2].as_str()));
    });
}

#[test]
fn the_lane_read_is_stored_with_the_grant_that_covered_it_and_is_read_again_only_after_a_new_head()
{
    with_scratch_worktree_root(|_| {
        let b = board(1);
        let heads = b.heads.clone();
        let id = b.ids[0].clone();
        let port = FakePort::default();
        port.answer(&heads[0], RiskLane::OneWay, "decided path");

        let db = tick_with(b, &port, &Limits::default(), Timestamp::now());
        tick(
            &db,
            &FakeHost(port.clone()),
            &Limits::default(),
            Timestamp::now(),
        );

        assert_eq!(*port.reads.lock().unwrap(), [heads[0].clone()]);
        let conn = db.lock().unwrap();
        let (actor, grant): (String, Option<String>) = conn
            .query_row(
                "SELECT actor_id, json_extract(payload, '$.grant_id') FROM events \
                 WHERE event_type = 'story.lane_set' AND story_id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actor, AUTOPILOT_ACTOR_ID);
        assert!(grant.is_some_and(|g| !g.is_empty()));
    });
}

#[test]
fn a_story_that_turns_wide_at_landing_leaves_its_forming_batch_and_the_rest_land_without_it() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let (ids, keys, heads) = (b.ids.clone(), b.keys.clone(), b.heads.clone());
        join_batch(&mut b.conn, &b.project_id.clone(), None, &ids).unwrap();
        let port = FakePort::default();
        port.answer(&heads[0], RiskLane::Contained, "no rule matched");
        port.answer(&heads[1], RiskLane::Wide, "packages/core/**");

        let later = Timestamp::now() + SignedDuration::from_mins(11);
        let db = tick_with(b, &port, &Limits::default(), later);

        let mut calls = port.calls();
        calls.sort();
        let mut expected = vec![
            format!("open_request {}", keys[0]),
            format!("open_request {}", keys[1]),
        ];
        expected.sort();
        assert_eq!(calls, expected);
        let conn = db.lock().unwrap();
        let members: Vec<String> = conn
            .prepare("SELECT story_id FROM batch_stories bs JOIN batches b ON b.id = bs.batch_id WHERE b.solo = 0")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(members, [ids[0].clone()]);
        let left: i64 = count(
            &conn,
            "SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip' AND evidence_ref LIKE 'left its Batch: its Risk lane is wide%'",
        );
        assert_eq!(left, 1);
    });
}

#[test]
fn the_lane_read_runs_with_the_board_lock_free() {
    with_scratch_worktree_root(|_| {
        let b = board(1);
        let port = FakePort::default();
        port.answer(&b.heads[0], RiskLane::Contained, "no rule matched");
        port.lock_was_free.store(false, Ordering::SeqCst);

        tick_with(b, &port, &Limits::default(), Timestamp::now());

        assert_eq!(port.reads.lock().unwrap().len(), 1);
        assert!(port.lock_was_free.load(Ordering::SeqCst));
    });
}

#[test]
fn a_lane_that_cannot_be_read_keeps_the_story_out_of_every_landing_and_says_why_once() {
    with_scratch_worktree_root(|_| {
        let b = board(1);
        let (id, head) = (b.ids[0].clone(), b.heads[0].clone());
        let port = FakePort::default();
        port.fail(&head, "hk is not installed");
        let limits = Limits {
            batch_size: 1,
            ..Limits::default()
        };

        let db = tick_with(b, &port, &limits, Timestamp::now());
        tick(&db, &FakeHost(port.clone()), &limits, Timestamp::now());

        assert!(port.calls().is_empty());
        let conn = db.lock().unwrap();
        assert_eq!(state(&conn, &id), "in_review");
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip' AND evidence_ref = 'its Risk lane could not be read: hk is not installed'"
            ),
            1
        );
    });
}

#[test]
fn a_project_with_no_lane_command_keeps_the_lane_its_story_has() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        set_lane_command(&mut b.conn, &b.human.clone(), &b.project_id.clone(), None).unwrap();
        b.conn
            .execute(
                "INSERT INTO story_lanes (story_id, lane, source, classified_at) VALUES (?1, 'wide', 'shaping', '2026-11-28T00:00:00+00:00')",
                [&b.ids[0]],
            )
            .unwrap();
        let keys = b.keys.clone();
        let port = FakePort::default();
        let limits = Limits {
            batch_size: 1,
            ..Limits::default()
        };

        tick_with(b, &port, &limits, Timestamp::now());

        assert!(port.reads.lock().unwrap().is_empty());
        let mut calls = port.calls();
        calls.sort();
        let mut expected = vec![
            format!("open_request {}", keys[0]),
            format!("open_request {}", keys[1]),
        ];
        expected.sort();
        assert_eq!(calls, expected);
    });
}

#[test]
fn a_story_that_changes_the_adapter_file_is_one_way_in_a_project_with_no_lane_command() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        set_lane_command(&mut b.conn, &b.human.clone(), &b.project_id.clone(), None).unwrap();
        let (keys, heads) = (b.keys.clone(), b.heads.clone());
        let port = FakePort::default();
        port.touch_one_way_path(&heads[0], ".flywheel/adapter.json");
        let limits = Limits {
            batch_size: 1,
            ..Limits::default()
        };

        let conn = tick_with(b, &port, &limits, Timestamp::now());

        assert!(port.reads.lock().unwrap().is_empty());
        assert_eq!(port.calls(), vec![format!("open_request {}", keys[1])]);
        let lane: String = conn
            .lock()
            .unwrap()
            .query_row(
                "SELECT lane FROM story_lanes WHERE head_sha = ?1",
                [&heads[0]],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(lane, "one_way");
    });
}

#[test]
fn a_lane_is_stored_only_for_a_story_whose_epic_holds_a_live_grant() {
    with_scratch_worktree_root(|_| {
        let mut b = board(1);
        let epic: String = b
            .conn
            .query_row(
                "SELECT epic_id FROM stories WHERE id = ?1",
                [&b.ids[0]],
                |r| r.get(0),
            )
            .unwrap();
        withdraw_grant(&mut b.conn, &b.human, &epic).unwrap();

        let refused = record_landing_lane(&mut b.conn, &b.ids[0], RiskLane::Wide, "x", &b.heads[0]);

        assert!(refused.is_err());
        assert!(story_lane(&b.conn, &b.ids[0]).unwrap().is_none());
    });
}

/// One pass of the landing check's lane read, as phase zero of a tick runs it.
fn read_pass(conn: &mut Connection, port: &mut FakePort) {
    let candidates = lane::candidates(conn).unwrap();
    lane::store_lanes(conn, lane::read_lanes(port, candidates));
}

#[test]
fn a_story_in_a_project_with_no_lane_command_is_read_once_per_handed_off_head() {
    with_scratch_worktree_root(|_| {
        let mut b = board(1);
        set_lane_command(&mut b.conn, &b.human.clone(), &b.project_id.clone(), None).unwrap();
        b.conn
            .execute(
                "INSERT INTO story_lanes (story_id, lane, source, classified_at) VALUES (?1, 'wide', 'shaping', '2026-11-28T00:00:00+00:00')",
                [&b.ids[0]],
            )
            .unwrap();
        let (id, head) = (b.ids[0].clone(), b.heads[0].clone());
        let port = FakePort::default();

        let mut port = port;
        let mut conn = b.conn;
        for _ in 0..6 {
            read_pass(&mut conn, &mut port);
        }

        assert_eq!(
            port.diffs.lock().unwrap().as_slice(),
            std::slice::from_ref(&head)
        );
        {
            let lane = story_lane(&conn, &id).unwrap().unwrap();
            assert_eq!(lane.lane.as_str(), "wide");
            assert_eq!(lane.source, LaneSource::Shaping);
            assert_eq!(
                count(
                    &conn,
                    "SELECT COUNT(*) FROM events WHERE event_type = 'story.lane_set'"
                ),
                0
            );
        }

        let new_head = "b".repeat(40);
        {
            conn.execute(
                "UPDATE reviews SET head_sha = ?1 WHERE story_id = ?2",
                [&new_head, &id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO run_ledger (id, subject_type, subject_id, kind, actor_id, head_sha, verdict, started_at, recorded_at, check_id, exit_code, output_tail) \
                 SELECT 'Z' || substr(id, 2), subject_type, subject_id, kind, actor_id, ?1, verdict, started_at, recorded_at, check_id, exit_code, output_tail \
                 FROM run_ledger WHERE kind = 'check' AND head_sha = ?2",
                [&new_head, &head],
            )
            .unwrap();
        }
        for _ in 0..3 {
            read_pass(&mut conn, &mut port);
        }

        assert_eq!(*port.diffs.lock().unwrap(), [head, new_head]);
    });
}

#[test]
fn a_read_that_fails_in_a_project_with_no_lane_command_writes_one_skip_per_head() {
    with_scratch_worktree_root(|_| {
        let mut b = board(1);
        set_lane_command(&mut b.conn, &b.human.clone(), &b.project_id.clone(), None).unwrap();
        let head = b.heads[0].clone();
        let port = FakePort::default();
        port.fail_diff(&head, "git is gone");

        let db = tick_with(b, &port, &Limits::default(), Timestamp::now());
        for _ in 0..5 {
            tick(
                &db,
                &FakeHost(port.clone()),
                &Limits::default(),
                Timestamp::now(),
            );
        }

        assert_eq!(port.diffs.lock().unwrap().len(), 1);
        let conn = db.lock().unwrap();
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip' AND evidence_ref = 'its Risk lane could not be read: git is gone'"
            ),
            1
        );
    });
}
