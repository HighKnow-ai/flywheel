//! A red Merge gate of a Batch (ADR 0050): a red that traces to one Story removes it, an untraceable
//! red splits the Batch, an infrastructure red runs the gate again and then holds, a Story's third
//! Correction escalates it, and a closed request leaves nothing stuck. Git and the forge sit behind
//! `LandingPort`; here a fake records each call.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::autopilot::batch::{
    apply_watch, join_batch, land_batch, load_watches, BatchPlan, Commanded, LandingPort,
    LandingRead, Opened, Watch,
};
use flywheel_core::autopilot::red_batch::{act_on_red, decide, Red, StoryPaths};
use flywheel_core::autopilot::rules::{plan, Action, Limits};
use flywheel_core::autopilot::snapshot::load_snapshot;
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::{grant_epic, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::handoff::hand_off;
use flywheel_core::domain::run_ledger::{append_correction, correction_count, handed_off_head};
use flywheel_core::domain::session::{agent_actor_id, close_session, start_session, SessionStatus};
use flywheel_core::domain::story::{get_story, set_story_state, Story, StoryState};
use flywheel_core::domain::task::{add_task, set_task_state, TaskState};
use flywheel_core::domain::worktree::ensure_worktree;
use flywheel_core::forge::{Forge, Gate, GateClass, GateVerdict, Request, RequestState};
use flywheel_core::query::needs_you::{needs_you, NeedsYouKind};
use jiff::Timestamp;
use rusqlite::Connection;
use tempfile::TempDir;

const GITHUB: &str = "https://github.com/acme/app.git";
const URL: &str = "https://github.com/acme/app/pull/9";

#[derive(Clone, Default)]
struct FakePort {
    calls: Arc<Mutex<Vec<String>>>,
    verdict: Option<GateVerdict>,
    /// The files each head changed.
    paths: HashMap<String, Vec<String>>,
}

impl FakePort {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn with_verdict(class: GateClass, paths: &[&str]) -> Self {
        Self {
            verdict: Some(GateVerdict {
                class,
                failing_paths: paths.iter().map(|p| p.to_string()).collect(),
            }),
            ..Self::default()
        }
    }

    fn log(&self, line: String) {
        self.calls.lock().unwrap().push(line);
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
        Some(GITHUB.to_string())
    }

    fn open_request(&mut self, _forge: Forge, plan: &BatchPlan) -> Result<Opened, String> {
        self.log(format!("open_request {}", keys(plan)));
        Ok(Opened {
            url: URL.to_string(),
            head_sha: "a".repeat(40),
            note: None,
        })
    }

    fn run_command(&mut self, _command: &str, _plan: &BatchPlan) -> Result<Commanded, String> {
        Err("no command".to_string())
    }

    fn read_landing(&mut self, _: Forge, _: &Path, _: &str) -> Result<LandingRead, String> {
        Err("no answer".to_string())
    }

    fn gate_verdict(&mut self, _: Forge, _: &Path, _: &str) -> Option<GateVerdict> {
        self.verdict.clone()
    }

    fn story_paths(&mut self, _: &Path, _: &str, head: &str) -> Result<Vec<String>, String> {
        Ok(self.paths.get(head).cloned().unwrap_or_default())
    }

    fn rerun_gate(&mut self, _: Forge, _: &Path, _: &str) -> Result<(), String> {
        self.log("rerun_gate".to_string());
        Ok(())
    }

    fn close_request(&mut self, _: Forge, _: &Path, _: &str) -> Result<(), String> {
        self.log("close_request".to_string());
        Ok(())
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
        _repo: repo,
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

    fn count(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

impl Board {
    fn head(&self, story: &Story) -> String {
        handed_off_head(&self.conn, &story.id).unwrap().unwrap()
    }

    /// Every Story lands in one Batch, and the landing tick's watch of it is returned.
    fn landed(&mut self, port: &mut FakePort) -> Watch {
        let ids = self.ids();
        let (batch_id, _) = join_batch(&mut self.conn, &self.project_id, None, &ids).unwrap();
        land_batch(&mut self.conn, port, &batch_id).unwrap();
        load_watches(&self.conn).unwrap().remove(0)
    }

    /// The red gate of the open request, read by the landing tick.
    fn red(&mut self, port: &mut FakePort, watch: &Watch) -> Result<(), String> {
        let read = LandingRead {
            request: Some(Request {
                state: RequestState::Open,
                url: URL.to_string(),
                merge_commit: None,
            }),
            gate: Gate::Red("failed: gate".to_string()),
        };
        act_on_red(&mut self.conn, port, watch, &read).map(|_| ())
    }

    fn corrections(&self, story: &Story) -> i64 {
        correction_count(&self.conn, &story.id).unwrap()
    }
}

fn story_paths(id: &str, paths: &[&str]) -> StoryPaths {
    StoryPaths {
        story_id: id.to_string(),
        paths: paths.iter().map(|p| p.to_string()).collect(),
    }
}

fn verdict(class: GateClass, paths: &[&str]) -> GateVerdict {
    GateVerdict {
        class,
        failing_paths: paths.iter().map(|p| p.to_string()).collect(),
    }
}

#[test]
fn decide_traces_a_red_only_when_every_failing_path_is_one_storys_alone() {
    let stories = [
        story_paths("a", &["x.rs", "shared.rs"]),
        story_paths("b", &["y.rs", "shared.rs"]),
        story_paths("c", &["z.rs"]),
    ];
    let code = |paths: &[&str]| verdict(GateClass::Code, paths);
    assert_eq!(
        decide(Some(&code(&["y.rs"])), &stories),
        Red::Remove("b".into())
    );
    assert_eq!(
        decide(Some(&code(&["x.rs", "x.rs"])), &stories),
        Red::Remove("a".into())
    );
    assert_eq!(
        decide(Some(&code(&["x.rs", "y.rs"])), &stories),
        Red::Split,
        "two Stories"
    );
    assert_eq!(
        decide(Some(&code(&["shared.rs"])), &stories),
        Red::Split,
        "two owners"
    );
    assert_eq!(
        decide(Some(&code(&["other.rs"])), &stories),
        Red::Split,
        "no owner"
    );
    assert_eq!(decide(Some(&code(&[])), &stories), Red::Split, "no path");
    assert_eq!(
        decide(Some(&verdict(GateClass::Unknown, &["y.rs"])), &stories),
        Red::Split
    );
    assert_eq!(
        decide(None, &stories),
        Red::Split,
        "a forge with no verdict as data"
    );
    assert_eq!(
        decide(
            Some(&verdict(GateClass::Infrastructure, &["y.rs"])),
            &stories
        ),
        Red::Infrastructure
    );
    assert_eq!(
        decide(None, &stories[..1]),
        Red::Remove("a".into()),
        "a Batch of one has no half"
    );
}

#[test]
fn a_red_verdict_tracing_to_one_story_removes_it_writes_one_correction_and_lands_the_rest_in_a_new_landing(
) {
    with_scratch_worktree_root(|_| {
        let mut b = board(3);
        let mut port = FakePort::with_verdict(GateClass::Code, &["file-1.txt"]);
        for story in &b.stories {
            port.paths.insert(
                b.head(story),
                vec![format!(
                    "file-{}.txt",
                    story.title.trim_start_matches("Story ")
                )],
            );
        }
        let watch = b.landed(&mut port);
        let old_landing = watch.landing_id.clone();

        b.red(&mut port, &watch).unwrap();

        let (s0, s1, s2) = (
            b.stories[0].clone(),
            b.stories[1].clone(),
            b.stories[2].clone(),
        );
        assert_eq!(
            port.calls(),
            [
                format!("open_request {}", b.keys()),
                "close_request".to_string(),
                format!("open_request {},{}", s0.key, s2.key),
            ]
        );
        assert_eq!(
            b.state(&s1),
            "running",
            "the removed Story goes back for a correction"
        );
        assert_eq!(
            (b.state(&s0), b.state(&s2)),
            ("landing".into(), "landing".into())
        );
        assert_eq!(b.corrections(&s1), 1);
        let (actor, evidence): (String, String) = b
            .conn
            .query_row(
                "SELECT actor_id, evidence_ref FROM run_ledger WHERE kind = 'correction'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actor, AUTOPILOT_ACTOR_ID);
        assert!(
            evidence.contains("failed: gate") && evidence.contains("file-1.txt"),
            "{evidence}"
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'replaced'"),
            1
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'landing'"),
            1
        );
        let landed: Vec<String> = b
            .conn
            .prepare("SELECT ls.story_id FROM landing_stories ls JOIN landings l ON l.id = ls.landing_id WHERE l.id != ?1 ORDER BY ls.position")
            .unwrap()
            .query_map([&old_landing], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(landed, [s0.id.clone(), s2.id.clone()]);
        let event_grants: i64 = b.count(
            "SELECT COUNT(*) FROM events WHERE event_type = 'story.corrected' AND json_extract(payload, '$.grant_id') IS NOT NULL",
        );
        assert_eq!(event_grants, 1, "the correction event carries the grant id");

        let snapshot = load_snapshot(&b.conn).unwrap();
        let actions = plan(&snapshot, Timestamp::now(), &Limits::default());
        assert!(
            actions.contains(&Action::Resume {
                project_id: b.project_id.clone(),
                story_id: s1.id.clone()
            }),
            "the plan starts the removed Story again: {actions:?}"
        );
    });
}

#[test]
fn an_untraceable_red_splits_the_batch_in_half_and_lands_each_half() {
    with_scratch_worktree_root(|_| {
        let mut b = board(4);
        let mut port = FakePort::default();
        let watch = b.landed(&mut port);

        b.red(&mut port, &watch).unwrap();

        let k: Vec<String> = b.stories.iter().map(|s| s.key.clone()).collect();
        assert_eq!(
            port.calls()[1..],
            [
                "close_request".to_string(),
                format!("open_request {},{}", k[0], k[1]),
                format!("open_request {},{}", k[2], k[3]),
            ]
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'landing'"),
            2
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM run_ledger WHERE kind = 'correction'"),
            0
        );
        for story in &b.stories {
            assert_eq!(b.state(story), "landing");
        }
    });
}

#[test]
fn an_infrastructure_red_removes_nothing_and_holds_the_batch_after_one_rerun() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let mut port = FakePort::with_verdict(GateClass::Infrastructure, &[]);
        let watch = b.landed(&mut port);

        b.red(&mut port, &watch).unwrap();
        assert_eq!(port.calls()[1..], ["rerun_gate".to_string()]);
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'landing'"),
            1
        );

        b.red(&mut port, &watch).unwrap();
        assert_eq!(
            port.calls()[1..],
            ["rerun_gate".to_string()],
            "the gate runs again once"
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'held'"),
            1
        );
        let note: String = b
            .conn
            .query_row("SELECT note FROM landings", [], |r| r.get(0))
            .unwrap();
        assert!(note.contains("infrastructure"), "{note}");
        assert_eq!(
            b.count("SELECT COUNT(*) FROM run_ledger WHERE kind = 'correction'"),
            0
        );
        for story in &b.stories {
            assert_eq!(b.state(story), "landing");
        }
        assert!(
            load_watches(&b.conn).unwrap().is_empty(),
            "a held Batch is no longer watched"
        );
        let kinds: Vec<NeedsYouKind> = needs_you(&b.conn, &b.project_id)
            .unwrap()
            .iter()
            .map(|i| i.kind)
            .collect();
        assert_eq!(
            kinds,
            [NeedsYouKind::Review, NeedsYouKind::Review],
            "the Developer sees it"
        );
    });
}

#[test]
fn a_storys_third_correction_escalates_it_and_its_fourth_start_never_happens() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let mut port = FakePort::with_verdict(GateClass::Code, &["file-0.txt"]);
        for story in &b.stories {
            port.paths.insert(
                b.head(story),
                vec![format!(
                    "file-{}.txt",
                    story.title.trim_start_matches("Story ")
                )],
            );
        }
        let culprit = b.stories[0].clone();
        for note in ["first", "second"] {
            append_correction(&b.conn, AUTOPILOT_ACTOR_ID, &culprit.id, None, note).unwrap();
        }
        let watch = b.landed(&mut port);

        b.red(&mut port, &watch).unwrap();

        assert_eq!(b.corrections(&culprit), 3);
        assert_eq!(b.state(&culprit), "in_review", "an escalated Story stops");
        let items = needs_you(&b.conn, &b.project_id).unwrap();
        let escalated = items
            .iter()
            .find(|i| i.kind == NeedsYouKind::Escalated)
            .expect("an Escalated item names the Story");
        assert_eq!(escalated.id, culprit.id);
        assert_eq!(escalated.escalation.as_ref().unwrap().corrections, 3);
        assert_eq!(
            b.count("SELECT COUNT(*) FROM events WHERE event_type = 'story.escalated'"),
            1
        );

        let actions = plan(
            &load_snapshot(&b.conn).unwrap(),
            Timestamp::now(),
            &Limits::default(),
        );
        let touches = |a: &Action| match a {
            Action::Start { story_id, .. } | Action::Resume { story_id, .. } => {
                story_id == &culprit.id
            }
            Action::FormBatch { story_ids, .. } => story_ids.contains(&culprit.id),
            _ => false,
        };
        assert!(
            !actions.iter().any(touches),
            "no start and no Batch for the escalated Story: {actions:?}"
        );

        set_story_state(&mut b.conn, &b.human, &culprit.id, StoryState::Running).unwrap();
        // A Ready Story with three corrections is skipped, never started.
        b.conn
            .execute(
                "UPDATE stories SET state = 'ready' WHERE id = ?1",
                [&culprit.id],
            )
            .unwrap();
        let actions = plan(
            &load_snapshot(&b.conn).unwrap(),
            Timestamp::now(),
            &Limits::default(),
        );
        assert!(
            actions.iter().any(|a| matches!(a, Action::Skip { story_id, reason } if story_id == &culprit.id && reason.starts_with("escalated"))),
            "{actions:?}"
        );
        assert!(!actions
            .iter()
            .any(|a| matches!(a, Action::Start { story_id, .. } if story_id == &culprit.id)));
    });
}

#[test]
fn a_closed_request_returns_its_stories_to_review_and_is_not_landed_again() {
    with_scratch_worktree_root(|_| {
        let mut b = board(2);
        let mut port = FakePort::default();
        let watch = b.landed(&mut port);

        apply_watch(
            &mut b.conn,
            &watch,
            Ok(LandingRead {
                request: Some(Request {
                    state: RequestState::Closed,
                    url: URL.to_string(),
                    merge_commit: None,
                }),
                gate: Gate::Pending,
            }),
        )
        .unwrap();

        for story in &b.stories {
            assert_eq!(b.state(story), "in_review");
        }
        assert_eq!(
            b.count("SELECT COUNT(*) FROM batches WHERE state = 'closed'"),
            1
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM landings WHERE request_state = 'closed'"),
            1
        );
        assert!(load_watches(&b.conn).unwrap().is_empty());
        let actions = plan(
            &load_snapshot(&b.conn).unwrap(),
            Timestamp::now(),
            &Limits::default(),
        );
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, Action::FormBatch { .. } | Action::LandSingly { .. })),
            "a request the Developer closed is not landed again: {actions:?}"
        );
        assert_eq!(
            b.count("SELECT COUNT(*) FROM run_ledger WHERE kind = 'skip'"),
            2
        );
    });
}
