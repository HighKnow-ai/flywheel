//! The thin apply step and the tick (ADR 50): a Start launches unattended and records its grant, a
//! repeated Skip writes one ledger row, and a tick with no live grant does nothing.

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, shape_story, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{apply_action, record_skip, tick, Host};
use flywheel_core::autopilot::rules::{Action, Limits};
use flywheel_core::domain::authority::{grant_epic, withdraw_grant};
use flywheel_core::domain::story::{get_story, set_story_state, StoryState};
use flywheel_core::domain::story_spend::{append_spend, set_story_spend, Basis};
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

struct FailingPort;

impl LaunchPort for FailingPort {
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

    fn send(&mut self, _repo_path: &str, _request: &serde_json::Value) -> Result<(), String> {
        Err("the sidecar refused the spawn".to_string())
    }
}

struct FailingHost;

impl Host for FailingHost {
    fn launch_port(&self) -> impl LaunchPort {
        FailingPort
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

fn skip_rows(conn: &Connection, story_id: &str) -> Vec<String> {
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
fn a_start_launches_unattended_and_records_the_grant() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Granted");
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        let grant = grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        let host = RecordingHost::default();

        let notices = apply_action(
            &mut conn,
            &mut RecordingPort(Arc::clone(&host.sent)),
            &Action::Start {
                project_id: project.id.clone(),
                story_id: story.id.clone(),
            },
        )
        .expect("a granted Epic's Ready Story starts");

        assert_eq!(state_of(&conn, &story.id), "running");
        assert_eq!(host.sent.lock().unwrap().len(), 1);
        let entities: Vec<_> = notices.iter().map(|n| n.entity).collect();
        assert_eq!(entities, ["session", "story"]);
        let (actor, grant_id): (String, String) = conn
            .query_row(
                "SELECT actor_id, json_extract(payload, '$.grant_id') FROM events \
                 WHERE event_type = 'session.launched_unattended'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actor, flywheel_core::domain::authority::AUTOPILOT_ACTOR_ID);
        assert_eq!(grant_id, grant.id);
    });
}

#[test]
fn a_start_without_a_live_grant_is_refused_by_authority() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Withdrawn");
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        withdraw_grant(&mut conn, &human, &story.epic_id).unwrap();
        let host = RecordingHost::default();

        let refused = apply_action(
            &mut conn,
            &mut RecordingPort(Arc::clone(&host.sent)),
            &Action::Start {
                project_id: project.id.clone(),
                story_id: story.id.clone(),
            },
        )
        .expect_err("no live grant, no start");

        assert!(refused.contains("no live grant"), "{refused}");
        assert!(host.sent.lock().unwrap().is_empty());
        assert_eq!(state_of(&conn, &story.id), "ready");
    });
}

#[test]
fn a_repeated_skip_writes_one_ledger_row_per_reason() {
    let (mut conn, human, project) = common::seeded_project();
    let story = new_story(&mut conn, &project.id, &human, "Blocked");

    let first = record_skip(&conn, &story.id, "waits for FLY-3").unwrap();
    let again = record_skip(&conn, &story.id, "waits for FLY-3").unwrap();
    assert_eq!(first.iter().count(), 1);
    assert!(
        again.is_empty(),
        "the same reason writes and notifies nothing"
    );
    assert_eq!(skip_rows(&conn, &story.id), ["waits for FLY-3"]);

    record_skip(&conn, &story.id, "prepare-only").unwrap();
    record_skip(&conn, &story.id, "prepare-only").unwrap();
    assert_eq!(
        skip_rows(&conn, &story.id),
        ["waits for FLY-3", "prepare-only"]
    );
}

#[test]
fn the_tick_does_nothing_with_no_live_grant() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Ungranted");
        shape_story(&mut conn, &human, &story.id);
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        let db = Mutex::new(conn);
        let host = RecordingHost::default();

        let notices = tick(&db, &host, &Limits::default(), now());

        assert!(notices.is_empty());
        assert_eq!(*host.ports_made.lock().unwrap(), 0);
        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &story.id), "ready");
        let rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
    });
}

#[test]
fn the_tick_starts_a_granted_ready_story_and_skips_a_prepare_only_one_once() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let go = new_story(&mut conn, &project.id, &human, "Go");
        shape_story(&mut conn, &human, &go.id);
        set_story_state(&mut conn, &human, &go.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &go.epic_id).unwrap();
        let held = new_story(&mut conn, &project.id, &human, "Prepare only");
        set_story_state(&mut conn, &human, &held.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &held.epic_id).unwrap();
        conn.execute(
            "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
            [&held.id],
        )
        .unwrap();
        let db = Mutex::new(conn);
        let host = RecordingHost::default();

        let first = tick(&db, &host, &Limits::default(), now());
        let second = tick(&db, &host, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &go.id), "running");
        assert_eq!(state_of(&conn, &held.id), "ready");
        assert_eq!(
            host.sent.lock().unwrap().len(),
            1,
            "one spawn, for the one Start"
        );
        assert_eq!(
            skip_rows(&conn, &held.id).len(),
            1,
            "one Skip row over two ticks"
        );
        assert!(first.iter().any(|n| n.entity == "session"));
        assert!(
            second.is_empty(),
            "the second tick changes nothing: {second:?}"
        );
    });
}

#[test]
fn the_snapshot_reads_ready_stories_with_their_grant_and_the_stored_limits() {
    use flywheel_core::autopilot::rules::LimitStatus;
    use flywheel_core::autopilot::snapshot::load_snapshot;

    let (mut conn, human, project) = common::seeded_project();
    let granted = new_story(&mut conn, &project.id, &human, "Granted");
    let ungranted = new_story(&mut conn, &project.id, &human, "Ungranted");
    for story in [&granted, &ungranted] {
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
    }
    grant_epic(&mut conn, &human, &granted.epic_id).unwrap();
    conn.execute(
        "INSERT INTO rate_limit_facts (project_id, limit_type, status, utilization, resets_at, observed_at) \
         VALUES (?1, 'seven_day', 'allowed_warning', 0.81, '2026-11-30T00:00:00.000000+00:00', '2026-11-28T00:00:00.000000+00:00')",
        [&project.id],
    )
    .unwrap();

    let snapshot = load_snapshot(&conn).unwrap();

    let view = &snapshot.projects[0];
    assert_eq!(view.running_unattended, 0);
    let granted_flags: Vec<_> = view
        .stories
        .iter()
        .map(|s| (s.id.as_str(), s.granted))
        .collect();
    assert_eq!(
        granted_flags,
        [(granted.id.as_str(), true), (ungranted.id.as_str(), false)]
    );
    assert_eq!(view.limits[0].status, LimitStatus::Warning);
    assert_eq!(view.limits[0].utilization, Some(0.81));
    assert_eq!(
        view.limits[0].resets_at,
        Some("2026-11-30T00:00:00Z".parse().unwrap())
    );
    assert_eq!(snapshot.last_served_project, None);
}

#[test]
fn a_story_whose_cap_is_spent_is_skipped_with_the_cap_and_never_launched() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Spent");
        shape_story(&mut conn, &human, &story.id);
        set_story_spend(&mut conn, &human, &story.id, None, Some(10.0)).unwrap();
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        append_spend(&conn, &story.id, "session", 10.0, Basis::Estimate, None).unwrap();
        let db = Mutex::new(conn);
        let host = RecordingHost::default();

        tick(&db, &host, &Limits::default(), now());
        tick(&db, &host, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &story.id), "ready");
        assert!(host.sent.lock().unwrap().is_empty(), "no launch");
        let skips = skip_rows(&conn, &story.id);
        assert_eq!(skips.len(), 1, "one Skip row over two ticks");
        assert!(
            skips[0].contains("spend cap of $10.00 is spent"),
            "{skips:?}"
        );
    });
}

#[test]
fn a_failing_launch_parks_the_story_once_and_the_next_tick_leaves_it_alone() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &human, "Fails to launch");
        shape_story(&mut conn, &human, &story.id);
        set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        let db = Mutex::new(conn);
        let sessions = |db: &Mutex<Connection>| -> i64 {
            db.lock()
                .unwrap()
                .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
                .unwrap()
        };

        let first = tick(&db, &FailingHost, &Limits::default(), now());
        let sessions_after_first = sessions(&db);
        let second = tick(&db, &FailingHost, &Limits::default(), now());

        let conn = db.lock().unwrap();
        let (reason, actor): (String, String) = conn
            .query_row(
                "SELECT s.parked_reason, e.actor_id FROM stories s \
                 JOIN events e ON e.story_id = s.id AND e.event_type = 'story.parked' \
                 WHERE s.id = ?1",
                [&story.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("the Story is parked, by one event");
        assert!(reason.contains("the sidecar refused the spawn"), "{reason}");
        assert_eq!(actor, flywheel_core::domain::authority::AUTOPILOT_ACTOR_ID);
        assert_eq!(state_of(&conn, &story.id), "ready");
        assert!(first.iter().any(|n| n.entity == "story"));
        assert_eq!(sessions_after_first, 1, "the one failed attempt");
        drop(conn);
        assert_eq!(sessions(&db), 1, "the next tick wrote no other session");
        let conn = db.lock().unwrap();
        assert_eq!(skip_rows(&conn, &story.id).len(), 1, "one Skip row: parked");
        assert!(
            second.iter().all(|n| n.entity != "session"),
            "the next tick launches nothing: {second:?}"
        );
    });
}
