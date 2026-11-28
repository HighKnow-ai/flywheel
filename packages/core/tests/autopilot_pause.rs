//! Pause (a project) and Withdraw (an Epic) as the tick sees them (ADR 46, ADR 50): neither stops
//! work that runs, and both stop new starts. Both are the Developer's acts and each writes one event.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, shape_story, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{tick, Host};
use flywheel_core::autopilot::rules::Limits;
use flywheel_core::autopilot::snapshot::load_snapshot;
use flywheel_core::domain::authority::{grant_epic, withdraw_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::autopilot_pause::{pause_project, resume_project};
use flywheel_core::domain::story::{create_story, get_story, set_story_state, StoryState};
use flywheel_core::launch::LaunchPort;
use jiff::Timestamp;
use rusqlite::Connection;

#[derive(Clone, Default)]
struct RecordingHost {
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    ports_made: Arc<Mutex<usize>>,
}

struct RecordingPort(Arc<Mutex<Vec<serde_json::Value>>>);

impl LaunchPort for RecordingPort {
    fn find_claude(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resolve_env(
        &mut self,
        _conn: &Connection,
        _project_id: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        Ok(HashMap::new())
    }

    fn merge_shim(
        &mut self,
        _env: &mut HashMap<String, String>,
        _run_id: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn send(&mut self, _repo_path: &str, request: &serde_json::Value) -> Result<(), String> {
        self.0.lock().unwrap().push(request.clone());
        Ok(())
    }
}

impl Host for RecordingHost {
    fn launch_port(&self) -> impl LaunchPort {
        *self.ports_made.lock().unwrap() += 1;
        RecordingPort(Arc::clone(&self.sent))
    }

    fn with_story_lock<T>(&self, _story_id: &str, work: impl FnOnce() -> T) -> T {
        work()
    }
}

fn now() -> Timestamp {
    "2026-11-28T12:00:00Z".parse().unwrap()
}

fn state_of(conn: &Connection, story_id: &str) -> String {
    get_story(conn, story_id).unwrap().unwrap().state
}

fn running_sessions(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM sessions WHERE status = 'running'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn events_of(conn: &Connection, event_type: &str) -> Vec<String> {
    conn.prepare("SELECT actor_id FROM events WHERE event_type = ?1")
        .unwrap()
        .query_map([event_type], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn skip_reasons(conn: &Connection, story_id: &str) -> Vec<String> {
    conn.prepare(
        "SELECT evidence_ref FROM run_ledger WHERE subject_id = ?1 AND kind = 'skip' ORDER BY recorded_at, id",
    )
    .unwrap()
    .query_map([story_id], |r| r.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

#[test]
fn a_paused_project_starts_nothing_and_leaves_its_running_session_alone() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let running = new_story(&mut conn, &project.id, &human, "Running");
        shape_story(&mut conn, &human, &running.id);
        set_story_state(&mut conn, &human, &running.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &running.epic_id).unwrap();
        let db = Mutex::new(conn);
        let host = RecordingHost::default();
        tick(&db, &host, &Limits::default(), now());

        let mut conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &running.id), "running");
        let waiting = create_story(&mut conn, &human, &running.epic_id, "Waiting").unwrap();
        shape_story(&mut conn, &human, &waiting.id);
        set_story_state(&mut conn, &human, &waiting.id, StoryState::Ready).unwrap();
        pause_project(&mut conn, &human, &project.id).unwrap();
        drop(conn);

        tick(&db, &host, &Limits::default(), now());
        tick(&db, &host, &Limits::default(), now());

        let mut conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &waiting.id), "ready");
        assert_eq!(skip_reasons(&conn, &waiting.id), ["paused"]);
        assert_eq!(state_of(&conn, &running.id), "running");
        assert_eq!(running_sessions(&conn), 1);
        assert_eq!(host.sent.lock().unwrap().len(), 1, "no new spawn");

        resume_project(&mut conn, &human, &project.id).unwrap();
        drop(conn);
        tick(&db, &host, &Limits::default(), now());
        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &waiting.id), "running");
        assert_eq!(host.sent.lock().unwrap().len(), 2);
    });
}

#[test]
fn the_snapshot_carries_the_pause_switch_of_each_project() {
    let (mut conn, human, project) = common::seeded_project();
    assert!(!load_snapshot(&conn).unwrap().projects[0].paused);
    pause_project(&mut conn, &human, &project.id).unwrap();
    assert!(load_snapshot(&conn).unwrap().projects[0].paused);
    resume_project(&mut conn, &human, &project.id).unwrap();
    assert!(!load_snapshot(&conn).unwrap().projects[0].paused);
}

#[test]
fn after_withdraw_the_next_tick_starts_nothing_of_the_epic_and_its_session_runs_on() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let running = new_story(&mut conn, &project.id, &human, "Running");
        shape_story(&mut conn, &human, &running.id);
        set_story_state(&mut conn, &human, &running.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &running.epic_id).unwrap();
        let db = Mutex::new(conn);
        let host = RecordingHost::default();
        tick(&db, &host, &Limits::default(), now());

        let mut conn = db.lock().unwrap();
        let waiting = create_story(&mut conn, &human, &running.epic_id, "Waiting").unwrap();
        shape_story(&mut conn, &human, &waiting.id);
        set_story_state(&mut conn, &human, &waiting.id, StoryState::Ready).unwrap();
        withdraw_grant(&mut conn, &human, &running.epic_id).unwrap();
        drop(conn);

        tick(&db, &host, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &waiting.id), "ready");
        assert_eq!(state_of(&conn, &running.id), "running");
        assert_eq!(running_sessions(&conn), 1);
        assert_eq!(host.sent.lock().unwrap().len(), 1);
    });
}

#[test]
fn pause_and_resume_are_the_developers_acts_and_each_writes_one_event() {
    let (mut conn, human, project) = common::seeded_project();
    let agent = flywheel_core::domain::session::agent_actor_id(&conn).unwrap();
    for actor in [agent.as_str(), AUTOPILOT_ACTOR_ID, "no-such-actor"] {
        assert!(
            pause_project(&mut conn, actor, &project.id).is_err(),
            "{actor}"
        );
        assert!(
            resume_project(&mut conn, actor, &project.id).is_err(),
            "{actor}"
        );
    }
    assert!(!load_snapshot(&conn).unwrap().projects[0].paused);

    pause_project(&mut conn, &human, &project.id).unwrap();
    pause_project(&mut conn, &human, &project.id).unwrap();
    assert_eq!(
        events_of(&conn, "project.autopilot_paused"),
        std::slice::from_ref(&human)
    );
    resume_project(&mut conn, &human, &project.id).unwrap();
    resume_project(&mut conn, &human, &project.id).unwrap();
    assert_eq!(events_of(&conn, "project.autopilot_resumed"), [human]);
}

#[test]
fn withdraw_is_refused_for_every_actor_but_the_developer_and_writes_one_event() {
    let (mut conn, human, project) = common::seeded_project();
    let story = new_story(&mut conn, &project.id, &human, "Granted");
    grant_epic(&mut conn, &human, &story.epic_id).unwrap();
    let agent = flywheel_core::domain::session::agent_actor_id(&conn).unwrap();
    for actor in [agent.as_str(), AUTOPILOT_ACTOR_ID] {
        assert!(
            withdraw_grant(&mut conn, actor, &story.epic_id).is_err(),
            "{actor}"
        );
    }
    assert!(events_of(&conn, "epic.autopilot_withdrawn").is_empty());
    withdraw_grant(&mut conn, &human, &story.epic_id).unwrap();
    assert_eq!(events_of(&conn, "epic.autopilot_withdrawn"), [human]);
}

struct PausesAfterThePlan {
    inner: RecordingHost,
    db_path: String,
    human: String,
    project_id: String,
}

impl Host for PausesAfterThePlan {
    fn launch_port(&self) -> impl LaunchPort {
        self.inner.launch_port()
    }

    fn with_story_lock<T>(&self, story_id: &str, work: impl FnOnce() -> T) -> T {
        let mut beside = Connection::open(&self.db_path).unwrap();
        pause_project(&mut beside, &self.human, &self.project_id).unwrap();
        self.inner.with_story_lock(story_id, work)
    }
}

#[test]
fn a_pause_set_after_the_plan_read_the_board_skips_the_start() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Planned, then paused");
        shape_story(&mut conn, &human, &story.id);
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        let db_path = conn.path().unwrap().to_string();
        let db = Mutex::new(conn);
        let host = PausesAfterThePlan {
            inner: RecordingHost::default(),
            db_path,
            human: human.clone(),
            project_id: project.id.clone(),
        };

        let notices = tick(&db, &host, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &story.id), "ready");
        assert_eq!(skip_reasons(&conn, &story.id), ["paused"]);
        assert!(
            host.inner.sent.lock().unwrap().is_empty(),
            "nothing spawned"
        );
        assert!(
            notices.iter().all(|n| n.entity != "session"),
            "no session: {notices:?}"
        );
        assert_eq!(
            events_of(&conn, "story.parked").len(),
            0,
            "a pause parks nothing"
        );
    });
}
