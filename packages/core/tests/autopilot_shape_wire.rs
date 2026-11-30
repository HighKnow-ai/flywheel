//! The Shape check in the plan, and Shaping's Risk lane guess (#2117): a granted Ready Story the check
//! refuses is skipped with its reasons, and a Story that names paths gets a lane guess that the
//! landing check's reading replaces.

mod common;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{tick, Host};
use flywheel_core::autopilot::batch::{
    BatchPlan, Commanded, LandingPort, LandingRead, LaneRead, Opened,
};
use flywheel_core::autopilot::rules::{Limits, RiskLane};
use flywheel_core::autopilot::shaping_lane::named_paths;
use flywheel_core::autopilot::snapshot::{load_snapshot_with, ShapeFacts};
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::{grant_epic, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::story::{get_story, set_story_state, Story, StoryState};
use flywheel_core::domain::story_lane::{
    record_landing_lane, set_lane_command, story_lane, LaneSource,
};
use flywheel_core::forge::Forge;
use flywheel_core::launch::LaunchPort;
use jiff::Timestamp;
use rusqlite::Connection;

fn now() -> Timestamp {
    "2026-11-28T12:00:00Z".parse().unwrap()
}

#[derive(Clone, Default)]
struct Port {
    sent: Arc<Mutex<Vec<serde_json::Value>>>,
    paths_asked: Arc<Mutex<Vec<Vec<String>>>>,
    answer: Arc<Mutex<Option<Result<LaneRead, String>>>>,
}

impl LaunchPort for Port {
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
        self.sent.lock().unwrap().push(request.clone());
        Ok(())
    }
}

impl LandingPort for Port {
    fn remote_url(&mut self, _repo: &Path) -> Option<String> {
        None
    }

    fn open_request(&mut self, _forge: Forge, _plan: &BatchPlan) -> Result<Opened, String> {
        Err("not asked".to_string())
    }

    fn run_command(&mut self, _command: &str, _plan: &BatchPlan) -> Result<Commanded, String> {
        Err("not asked".to_string())
    }

    fn read_paths_lane(
        &mut self,
        _repo: &Path,
        command: &str,
        paths: &[String],
    ) -> Result<LaneRead, String> {
        assert_eq!(command, "hk adapter lane");
        self.paths_asked.lock().unwrap().push(paths.to_vec());
        self.answer
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Err("no answer".to_string()))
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

impl Host for Port {
    fn launch_port(&self) -> impl LaunchPort {
        self.clone()
    }

    fn with_story_lock<T>(&self, _story_id: &str, work: impl FnOnce() -> T) -> T {
        work()
    }

    fn landing_port(&self) -> Option<Box<dyn LandingPort + '_>> {
        Some(Box::new(self.clone()))
    }
}

/// A Story in a granted Epic of its own, Ready, with one criterion and, when `check`, its Check.
fn ready_story(
    conn: &mut Connection,
    project: &str,
    human: &str,
    title: &str,
    check: bool,
) -> Story {
    let story = new_story(conn, project, human, title);
    let criterion = create_criterion(conn, human, &story.id, "It works.").unwrap();
    if check {
        set_check(conn, human, &criterion.id, "true", None).unwrap();
    }
    set_story_state(conn, human, &story.id, StoryState::Ready).unwrap();
    grant_epic(conn, human, &story.epic_id).unwrap();
    story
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

fn state_of(conn: &Connection, id: &str) -> String {
    get_story(conn, id).unwrap().unwrap().state
}

#[test]
fn the_plan_starts_a_clean_ready_story_and_skips_one_the_shape_check_refuses_once() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let clean = ready_story(&mut conn, &project.id, &human, "Clean", true);
        let no_check = ready_story(&mut conn, &project.id, &human, "No check", false);
        let no_criterion = new_story(&mut conn, &project.id, &human, "No criterion");
        set_story_state(&mut conn, &human, &no_criterion.id, StoryState::Ready).unwrap();
        grant_epic(&mut conn, &human, &no_criterion.epic_id).unwrap();
        let db = Mutex::new(conn);
        let port = Port::default();

        tick(&db, &port, &Limits::default(), now());
        tick(&db, &port, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert_eq!(state_of(&conn, &clean.id), "running");
        assert_eq!(state_of(&conn, &no_check.id), "ready");
        assert_eq!(state_of(&conn, &no_criterion.id), "ready");
        let rows = skip_rows(&conn, &no_check.id);
        assert_eq!(rows.len(), 1, "one Skip row over two ticks");
        assert!(rows[0].contains("the Shape check refuses it"));
        assert!(rows[0].contains("criteria have no Check"));
        let rows = skip_rows(&conn, &no_criterion.id);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("It has no criterion."));
        assert_eq!(
            port.sent.lock().unwrap().len(),
            1,
            "one spawn, for the clean Story"
        );
    });
}

#[test]
fn the_snapshot_blocks_a_story_with_an_open_sub_issue_or_an_oversized_packet() {
    let (mut conn, human, project, _repo) = seeded_git_project();
    let open = ready_story(&mut conn, &project.id, &human, "Open", true);
    let big = ready_story(&mut conn, &project.id, &human, "Big", true);
    let fine = ready_story(&mut conn, &project.id, &human, "Fine", true);
    let facts = HashMap::from([
        (
            open.id.clone(),
            ShapeFacts {
                packet_tokens: None,
                open_sub_issues: 2,
            },
        ),
        (
            big.id.clone(),
            ShapeFacts {
                packet_tokens: Some(1_000_000),
                open_sub_issues: 0,
            },
        ),
    ]);

    let snapshot = load_snapshot_with(&conn, &HashMap::new(), &facts).unwrap();

    let blocked = |id: &str| {
        snapshot.projects[0]
            .stories
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .blocked
            .clone()
    };
    assert!(blocked(&open.id)
        .unwrap()
        .contains("2 sub-issue(s) are still open"));
    assert!(blocked(&big.id).unwrap().contains("Context packet"));
    assert_eq!(blocked(&fine.id), None);
}

#[test]
fn a_story_with_no_grant_is_not_judged() {
    let (mut conn, human, project, _repo) = seeded_git_project();
    let story = new_story(&mut conn, &project.id, &human, "Ungranted");
    set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();

    let snapshot = load_snapshot_with(&conn, &HashMap::new(), &HashMap::new()).unwrap();

    assert_eq!(snapshot.projects[0].stories[0].blocked, None);
}

#[test]
fn the_paths_a_text_names_are_found_and_prose_is_not() {
    assert_eq!(
        named_paths("Edit `infra/**` and ./packages/hk/src/lane.ts, see https://x.dev/a/b. Use Cargo.toml (not e.g. this)."),
        ["infra/**", "packages/hk/src/lane.ts", "Cargo.toml"]
    );
    assert_eq!(
        named_paths("Nothing named here, i.e. prose."),
        Vec::<String>::new()
    );
    assert_eq!(named_paths("`a/b` and a/b again"), ["a/b"]);
}

fn shaping_story(conn: &mut Connection, project: &str, human: &str, text: &str) -> Story {
    let story = new_story(conn, project, human, "Move the stack");
    conn.execute(
        "UPDATE stories SET description = ?1 WHERE id = ?2",
        rusqlite::params![text, story.id],
    )
    .unwrap();
    story
}

fn answer(port: &Port, lane: RiskLane, rule: &str) {
    *port.answer.lock().unwrap() = Some(Ok(LaneRead {
        lane,
        rule: rule.to_string(),
    }));
}

#[test]
fn shaping_a_story_that_names_infra_paths_stores_a_guess_the_landing_check_replaces() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        set_lane_command(&mut conn, &human, &project.id, Some("hk adapter lane")).unwrap();
        let story = shaping_story(
            &mut conn,
            &project.id,
            &human,
            "Change `infra/**` and infra/main.tf.",
        );
        let quiet = shaping_story(&mut conn, &project.id, &human, "Prose only.");
        let db = Mutex::new(conn);
        let port = Port::default();
        answer(&port, RiskLane::OneWay, "decided-paths: infra/**");

        tick(&db, &port, &Limits::default(), now());
        tick(&db, &port, &Limits::default(), now());

        assert_eq!(
            *port.paths_asked.lock().unwrap(),
            [vec!["infra/**".to_string(), "infra/main.tf".to_string()]],
            "asked once, only for the Story that names paths"
        );
        let mut conn = db.lock().unwrap();
        let guess = story_lane(&conn, &story.id).unwrap().unwrap();
        assert_eq!(guess.lane, RiskLane::OneWay);
        assert_eq!(guess.source, LaneSource::Shaping);
        assert_eq!(guess.rule.as_deref(), Some("decided-paths: infra/**"));
        assert!(story_lane(&conn, &quiet.id).unwrap().is_none());
        let actor: String = conn
            .query_row(
                "SELECT actor_id FROM events WHERE event_type = 'story.lane_set' AND story_id = ?1",
                [&story.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(actor, AUTOPILOT_ACTOR_ID);

        grant_epic(&mut conn, &human, &story.epic_id).unwrap();
        record_landing_lane(&mut conn, &story.id, RiskLane::Contained, "no rule", "abc").unwrap();
        let read = story_lane(&conn, &story.id).unwrap().unwrap();
        assert_eq!(
            (read.lane, read.source),
            (RiskLane::Contained, LaneSource::Landing)
        );
    });
}

#[test]
fn a_guess_never_replaces_a_landing_reading_and_a_refused_read_leaves_no_guess() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        set_lane_command(&mut conn, &human, &project.id, Some("hk adapter lane")).unwrap();
        let refused = shaping_story(&mut conn, &project.id, &human, "Touch infra/a.tf");
        let read = shaping_story(&mut conn, &project.id, &human, "Touch infra/b.tf");
        grant_epic(&mut conn, &human, &read.epic_id).unwrap();
        record_landing_lane(&mut conn, &read.id, RiskLane::Wide, "read", "abc").unwrap();
        let db = Mutex::new(conn);
        let port = Port::default();
        *port.answer.lock().unwrap() = Some(Err("the command takes no paths".to_string()));

        tick(&db, &port, &Limits::default(), now());

        let conn = db.lock().unwrap();
        assert!(story_lane(&conn, &refused.id).unwrap().is_none());
        assert_eq!(
            story_lane(&conn, &read.id).unwrap().unwrap().source,
            LaneSource::Landing
        );
        assert_eq!(
            port.paths_asked.lock().unwrap().len(),
            1,
            "the read Story is not asked"
        );
    });
}

#[test]
fn a_refused_read_is_asked_again_only_when_the_story_text_changes() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        set_lane_command(&mut conn, &human, &project.id, Some("hk adapter lane")).unwrap();
        let story = shaping_story(&mut conn, &project.id, &human, "Touch infra/a.tf");
        let db = Mutex::new(conn);
        let port = Port::default();
        *port.answer.lock().unwrap() = Some(Err("the command takes no paths".to_string()));

        tick(&db, &port, &Limits::default(), now());
        tick(&db, &port, &Limits::default(), now());
        assert_eq!(
            port.paths_asked.lock().unwrap().len(),
            1,
            "a second pass asks nothing"
        );

        db.lock()
            .unwrap()
            .execute(
                "UPDATE stories SET description = 'Touch infra/b.tf' WHERE id = ?1",
                [&story.id],
            )
            .unwrap();
        tick(&db, &port, &Limits::default(), now());
        tick(&db, &port, &Limits::default(), now());

        assert_eq!(
            *port.paths_asked.lock().unwrap().last().unwrap(),
            ["infra/b.tf".to_string()]
        );
        assert_eq!(
            port.paths_asked.lock().unwrap().len(),
            2,
            "a changed text asks once more"
        );
    });
}

#[test]
fn a_project_with_no_lane_command_gets_no_guess() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let story = shaping_story(&mut conn, &project.id, &human, "Touch infra/a.tf");
        let db = Mutex::new(conn);
        let port = Port::default();
        answer(&port, RiskLane::Wide, "x");

        tick(&db, &port, &Limits::default(), now());

        assert!(port.paths_asked.lock().unwrap().is_empty());
        assert!(story_lane(&db.lock().unwrap(), &story.id)
            .unwrap()
            .is_none());
    });
}
