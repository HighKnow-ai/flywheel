//! A Batch forms and lands (ADR 51): a closed Batch lands as one Landing of N Stories through
//! the project's route, and the landing tick marks every Story Merged when the request merges. Git
//! and the forge sit behind `LandingPort`; here a fake records each call.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{apply_action, tick, Host};
use flywheel_core::autopilot::batch::{
    apply_watch, join_batch, land_batch, load_watches, BatchPlan, Commanded, LandingPort,
    LandingRead, Opened,
};
use flywheel_core::autopilot::landing_port::build_landing_branch;
use flywheel_core::autopilot::rules::{Action, Limits};
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::{grant_epic, withdraw_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::handoff::hand_off;
use flywheel_core::domain::landing::{set_settings, LandingMode, LandingSettings};
use flywheel_core::domain::session::{agent_actor_id, close_session, start_session, SessionStatus};
use flywheel_core::domain::story::{get_story, set_story_state, Story, StoryState};
use flywheel_core::domain::task::{add_task, set_task_state, TaskState};
use flywheel_core::domain::worktree::ensure_worktree;
use flywheel_core::forge::{Forge, Gate, Request, RequestState};
use flywheel_core::launch::LaunchPort;
use jiff::Timestamp;
use rusqlite::Connection;
use tempfile::TempDir;

const GITHUB: &str = "https://github.com/acme/app.git";

#[derive(Clone, Default)]
struct FakePort {
    calls: Arc<Mutex<Vec<String>>>,
    remote: Option<String>,
    read: Arc<Mutex<Option<LandingRead>>>,
    refuse_open: bool,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl FakePort {
    fn github() -> Self {
        Self {
            remote: Some(GITHUB.to_string()),
            ..Self::default()
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn answer(&self, state: RequestState, gate: Gate, merge_commit: Option<&str>) {
        *self.read.lock().unwrap() = Some(LandingRead {
            request: Some(Request {
                state,
                url: "https://github.com/acme/app/pull/9".to_string(),
                merge_commit: merge_commit.map(str::to_string),
            }),
            gate,
        });
    }
}

fn keys(plan: &BatchPlan) -> String {
    plan.stories
        .iter()
        .map(|s| s.key.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

impl LandingPort for FakePort {
    fn remote_url(&mut self, _repo: &Path) -> Option<String> {
        self.remote.clone()
    }

    fn open_request(&mut self, forge: Forge, plan: &BatchPlan) -> Result<Opened, String> {
        self.bodies.lock().unwrap().push(plan.body.clone());
        self.calls.lock().unwrap().push(format!(
            "open_request {} {} stories {}",
            forge.as_str(),
            plan.landing_branch,
            keys(plan)
        ));
        if self.refuse_open {
            return Err("the push was refused".to_string());
        }
        Ok(Opened {
            url: "https://github.com/acme/app/pull/9".to_string(),
            head_sha: "a".repeat(40),
            note: None,
        })
    }

    fn run_command(&mut self, command: &str, plan: &BatchPlan) -> Result<Commanded, String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("run_command {command} stories {}", keys(plan)));
        Ok(Commanded {
            branch: Some("flywheel/hk-batch".to_string()),
        })
    }

    fn read_landing(
        &mut self,
        _forge: Forge,
        _repo: &Path,
        branch: &str,
    ) -> Result<LandingRead, String> {
        self.calls.lock().unwrap().push(format!("read {branch}"));
        self.read
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "no answer".to_string())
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
    repo: TempDir,
    stories: Vec<Story>,
}

/// `n` Stories In review whose Checks passed, each in a granted Epic of its own, in a project with a
/// real repository. Each Story committed its own file.
fn board(n: usize) -> Board {
    let (mut conn, human, project, repo) = seeded_git_project();
    let mut stories = Vec::new();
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
        stories.push(get_story(&conn, &story.id).unwrap().unwrap());
    }
    Board {
        conn,
        human,
        project_id: project.id,
        repo,
        stories,
    }
}

impl Board {
    fn ids(&self) -> Vec<String> {
        self.stories.iter().map(|s| s.id.clone()).collect()
    }

    fn keys(&self) -> String {
        self.stories
            .iter()
            .map(|s| s.key.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }

    fn state(&self, story: &Story) -> String {
        get_story(&self.conn, &story.id).unwrap().unwrap().state
    }

    fn settings(&mut self, settings: &LandingSettings) {
        set_settings(&mut self.conn, &self.human, &self.project_id, settings).unwrap();
    }

    /// The Stories join one new Batch and it closes and lands.
    fn land(&mut self, port: &mut FakePort) -> String {
        let ids = self.ids();
        let (batch_id, _) = join_batch(&mut self.conn, &self.project_id, None, &ids).unwrap();
        land_batch(&mut self.conn, port, &batch_id).unwrap();
        batch_id
    }

    fn count(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn command_mode() -> LandingSettings {
    LandingSettings {
        mode: LandingMode::Command,
        command: Some("hk adapter land --stories".to_string()),
        forge: Some(Forge::Github),
        method: "squash".to_string(),
    }
}

fn merged_events(conn: &Connection) -> Vec<(String, Option<String>)> {
    conn.prepare(
        "SELECT actor_id, json_extract(payload, '$.grant_id') FROM events WHERE event_type = 'story.merged' ORDER BY id",
    )
    .unwrap()
    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

#[test]
fn a_closed_batch_lands_as_one_landing_branch_and_one_request() {
    with_scratch_worktree_root(|_| {
        let mut b = board(3);
        let mut port = FakePort::github();
        let batch_id = b.land(&mut port);

        let expected = format!(
            "open_request github flywheel/batch-{} stories {}",
            batch_id.to_ascii_lowercase(),
            b.keys()
        );
        assert_eq!(port.calls(), [expected]);
        assert_eq!(b.count("SELECT COUNT(*) FROM landings"), 1);
        let in_landing: Vec<String> = b
            .conn
            .prepare("SELECT story_id FROM landing_stories ORDER BY position")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            in_landing,
            b.ids(),
            "the Stories land in the order they joined"
        );
        for story in &b.stories {
            assert_eq!(b.state(story), "landing");
        }
        assert_eq!(
            b.count(
                "SELECT COUNT(*) FROM batches WHERE state = 'landing' AND landing_id IS NOT NULL"
            ),
            1
        );
    });
}

#[test]
fn a_merged_request_marks_every_story_merged_as_autopilot() {
    with_scratch_worktree_root(|_| {
        let mut b = board(3);
        let mut port = FakePort::github();
        b.land(&mut port);
        let grant_ids: Vec<String> = b
            .conn
            .prepare("SELECT id FROM grants ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();

        let mut watches = load_watches(&b.conn).unwrap();
        assert_eq!(watches.len(), 1);
        let merge_commit = git(b.repo.path(), &["rev-parse", "main"]);
        apply_watch(
            &mut b.conn,
            &watches.remove(0),
            Ok(LandingRead {
                request: Some(Request {
                    state: RequestState::Merged,
                    url: "https://github.com/acme/app/pull/9".into(),
                    merge_commit: Some(merge_commit),
                }),
                gate: Gate::Green,
            }),
        )
        .unwrap();

        for story in &b.stories {
            assert_eq!(b.state(story), "merged");
        }
        let events = merged_events(&b.conn);
        assert_eq!(events.len(), 3);
        for (actor, grant) in events {
            assert_eq!(actor, AUTOPILOT_ACTOR_ID);
            assert!(grant_ids.contains(&grant.expect("the event carries the grant id")));
        }
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'landed'"),
            1
        );
        assert!(load_watches(&b.conn).unwrap().is_empty());
    });
}

#[test]
fn a_closed_batch_lands_as_one_command_call_with_the_stories_in_order() {
    with_scratch_worktree_root(|_| {
        let mut b = board(3);
        b.settings(&command_mode());
        let mut port = FakePort::default();
        b.land(&mut port);

        assert_eq!(
            port.calls(),
            [format!(
                "run_command hk adapter land --stories stories {}",
                b.keys()
            )]
        );
        assert_eq!(b.count("SELECT COUNT(*) FROM landings WHERE mode = 'command' AND branch = 'flywheel/hk-batch'"), 1);
        assert_eq!(b.count("SELECT COUNT(*) FROM landing_stories"), 3);
        for story in &b.stories {
            assert_eq!(b.state(story), "landing");
        }
    });
}

#[test]
fn a_command_landing_with_no_forge_to_ask_merges_every_story_when_it_exits() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        b.settings(&LandingSettings {
            forge: None,
            ..command_mode()
        });
        b.land(&mut FakePort::default());
        for story in &b.stories {
            assert_eq!(b.state(story), "merged");
        }
    });
}

#[test]
fn a_red_merge_gate_writes_one_ledger_row_and_changes_no_story() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let mut port = FakePort::github();
        b.land(&mut port);
        port.answer(RequestState::Open, Gate::Red("failed: unit".into()), None);

        let watch = load_watches(&b.conn).unwrap().remove(0);
        for _ in 0..2 {
            let read = port.read_landing(watch.forge, &watch.repo, &watch.branch);
            apply_watch(&mut b.conn, &watch, read).unwrap();
        }

        let (kind, subject, actor, verdict, evidence): (String, String, String, String, String) = b
            .conn
            .query_row(
                "SELECT kind, subject_type, actor_id, verdict, evidence_ref FROM run_ledger WHERE kind = 'merge_gate'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .expect("one Merge gate row, written once");
        assert_eq!(
            (
                kind.as_str(),
                subject.as_str(),
                actor.as_str(),
                verdict.as_str(),
                evidence.as_str()
            ),
            (
                "merge_gate",
                "landing",
                AUTOPILOT_ACTOR_ID,
                "red",
                "failed: unit"
            )
        );
        for story in &b.stories {
            assert_eq!(b.state(story), "landing");
        }
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'landing'"),
            1
        );
    });
}

#[test]
fn a_route_that_fails_leaves_every_story_in_review_and_says_why_once() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let mut port = FakePort {
            refuse_open: true,
            ..FakePort::github()
        };
        b.land(&mut port);
        for story in &b.stories {
            assert_eq!(b.state(story), "in_review");
        }
        assert_eq!(b.count("SELECT COUNT(*) FROM batches WHERE state = 'failed' AND note = 'the push was refused'"), 1);
        assert_eq!(
            b.count("SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip'"),
            2
        );
    });
}

#[test]
fn a_story_joins_one_batch_at_a_time() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let ids = b.ids();
        let (first, _) = join_batch(&mut b.conn, &b.project_id, None, &ids[..1]).unwrap();
        let (_, noticed) = join_batch(&mut b.conn, &b.project_id, Some(&first), &ids).unwrap();
        assert_eq!(noticed.iter().count(), 1, "only the second Story joined");
        assert_eq!(b.count("SELECT COUNT(*) FROM batch_stories"), 2);
    });
}

#[test]
fn a_project_with_no_route_lands_a_story_by_local_merge_as_autopilot() {
    with_scratch_worktree_root(|_| {
        let mut b = board(1);
        let story = b.stories[0].clone();
        let mut launch = NoLaunch;
        apply_action(
            &mut b.conn,
            &mut launch,
            &Action::LandSingly {
                project_id: b.project_id.clone(),
                story_id: story.id.clone(),
            },
        )
        .unwrap();
        assert_eq!(b.state(&story), "merged");
        assert_eq!(merged_events(&b.conn)[0].0, AUTOPILOT_ACTOR_ID);
        assert_eq!(b.count("SELECT COUNT(*) FROM landings"), 0);
    });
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
    ) -> anyhow::Result<std::collections::HashMap<String, String>> {
        Ok(Default::default())
    }

    fn merge_shim(
        &mut self,
        _env: &mut std::collections::HashMap<String, String>,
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

#[test]
fn the_tick_forms_a_batch_lands_it_and_marks_the_stories_merged_when_the_request_merges() {
    with_scratch_worktree_root(|_| {
        let b = board(3);
        let ids = b.ids();
        let stories = b.stories.clone();
        let repo = b.repo;
        let db = Mutex::new(b.conn);
        let port = FakePort::github();
        let host = FakeHost(port.clone());
        let limits = Limits {
            batch_size: 3,
            ..Limits::default()
        };
        let now: Timestamp = Timestamp::now();

        tick(&db, &host, &limits, now);
        {
            let conn = db.lock().unwrap();
            for story in &stories {
                assert_eq!(
                    get_story(&conn, &story.id).unwrap().unwrap().state,
                    "landing"
                );
            }
        }
        assert_eq!(port.calls().len(), 1, "{:?}", port.calls());

        let merge_commit = git(repo.path(), &["rev-parse", "main"]);
        port.answer(RequestState::Merged, Gate::Green, Some(&merge_commit));
        tick(&db, &host, &limits, now);
        let conn = db.lock().unwrap();
        for id in &ids {
            assert_eq!(get_story(&conn, id).unwrap().unwrap().state, "merged");
        }
    });
}

#[test]
fn a_request_that_merges_after_the_grant_was_withdrawn_still_marks_every_story_merged() {
    with_scratch_worktree_root(|_| {
        let b = board(2);
        let ids = b.ids();
        let epics: Vec<String> = b.stories.iter().map(|s| s.epic_id.clone()).collect();
        let (human, repo) = (b.human.clone(), b.repo);
        let db = Mutex::new(b.conn);
        let port = FakePort::github();
        let host = FakeHost(port.clone());
        let limits = Limits {
            batch_size: 2,
            ..Limits::default()
        };
        let now: Timestamp = Timestamp::now();

        tick(&db, &host, &limits, now);
        {
            let mut conn = db.lock().unwrap();
            for epic in &epics {
                withdraw_grant(&mut conn, &human, epic).unwrap();
            }
        }
        let merge_commit = git(repo.path(), &["rev-parse", "main"]);
        port.answer(RequestState::Merged, Gate::Green, Some(&merge_commit));
        tick(&db, &host, &limits, now);

        let conn = db.lock().unwrap();
        for id in &ids {
            assert_eq!(get_story(&conn, id).unwrap().unwrap().state, "merged");
        }
    });
}

#[test]
fn the_landing_branch_has_the_stories_merged_onto_the_base_in_order() {
    with_scratch_worktree_root(|_| {
        let b = board(2);
        let repo = b.repo.path();
        let stories: Vec<_> = b
            .stories
            .iter()
            .map(|s| {
                let wt = flywheel_core::domain::worktree::worktree_for_story(&b.conn, &s.id)
                    .unwrap()
                    .unwrap();
                flywheel_core::autopilot::batch::BatchStory {
                    id: s.id.clone(),
                    key: s.key.clone(),
                    title: s.title.clone(),
                    head: git(Path::new(&wt.path), &["rev-parse", "HEAD"]),
                    branch: wt.branch,
                    worktree_path: wt.path,
                }
            })
            .collect();

        let head = build_landing_branch(repo, "main", "flywheel/batch-x", &stories).unwrap();

        assert_eq!(git(repo, &["rev-parse", "flywheel/batch-x"]), head);
        let subjects = git(
            repo,
            &["log", "--merges", "--format=%s", "main..flywheel/batch-x"],
        );
        let expected: Vec<String> = stories
            .iter()
            .rev()
            .map(|s| format!("Merge {}: {}", s.key, s.title))
            .collect();
        assert_eq!(subjects.lines().collect::<Vec<_>>(), expected);
        for i in 0..2 {
            git(
                repo,
                &["cat-file", "-e", &format!("flywheel/batch-x:file-{i}.txt")],
            );
        }
    });
}

fn mirror(b: &Board, on: bool, issues: &[Option<u64>]) {
    b.conn
        .execute(
            "UPDATE projects SET mirror_enabled = ?1 WHERE id = ?2",
            rusqlite::params![on, b.project_id],
        )
        .unwrap();
    for (story, issue) in b.stories.iter().zip(issues) {
        b.conn
            .execute(
                "UPDATE stories SET issue_number = ?1 WHERE id = ?2",
                rusqlite::params![issue.map(|n| n as i64), story.id],
            )
            .unwrap();
    }
}

fn refs_in_body(b: &mut Board) -> Vec<String> {
    let mut port = FakePort::github();
    b.land(&mut port);
    let body = port.bodies.lock().unwrap()[0].clone();
    body.lines()
        .filter(|l| l.starts_with("Refs "))
        .map(str::to_string)
        .collect()
}

#[test]
fn a_batch_of_two_mirrored_stories_carries_one_refs_line_each_in_story_order() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        mirror(&b, true, &[Some(41), Some(7)]);
        assert_eq!(refs_in_body(&mut b), ["Refs #41", "Refs #7"]);
    });
}

#[test]
fn a_project_with_no_mirror_adds_no_refs_line() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        mirror(&b, false, &[Some(41), Some(7)]);
        assert!(refs_in_body(&mut b).is_empty());
    });
}

#[test]
fn a_story_with_no_issue_adds_no_refs_line() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        mirror(&b, true, &[None, Some(7)]);
        assert_eq!(refs_in_body(&mut b), ["Refs #7"]);
    });
}
