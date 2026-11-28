//! The exit test of Autopilot's dispatcher (#2115, ADRs 0050 to 0052): the Developer's one Accept of an
//! Epic Proposal is the only human act. The ticks then start each Story, check it, batch the Stories
//! and land them, and every Story ends Merged as Autopilot. When the Merge gate of a Batch goes red
//! and traces to one Story, that Story leaves with a Correction and the rest land.
//!
//! Only the process edges are fake: a launch port whose sessions the test plays to a hand-off (a real
//! commit, real Checks), and a landing port that stands for the forge.

mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::autopilot::apply::{tick, Host};
use flywheel_core::autopilot::batch::{BatchPlan, Commanded, LandingPort, LandingRead, Opened};
use flywheel_core::autopilot::rules::Limits;
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::{live_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::epic_proposal::{accept_epic_proposal, submit_epic_proposal};
use flywheel_core::domain::handoff::hand_off;
use flywheel_core::domain::run_ledger::correction_count;
use flywheel_core::domain::session::{agent_actor_id, close_session, SessionStatus};
use flywheel_core::domain::story::{create_story, get_story};
use flywheel_core::domain::task::{add_task, set_task_state, TaskState};
use flywheel_core::domain::worktree::worktree_for_story;
use flywheel_core::forge::{Forge, Gate, GateClass, GateVerdict, Request, RequestState};
use flywheel_core::launch::LaunchPort;
use jiff::Timestamp;
use rusqlite::Connection;

const GITHUB: &str = "https://github.com/acme/app.git";
const PULL: &str = "https://github.com/acme/app/pull/";

/// The forge's side: each request the PR route opened, and what its gate says.
#[derive(Default)]
struct FakeForge {
    /// The landing branches opened, in order.
    opened: Vec<String>,
    closed: Vec<String>,
    /// The branch whose gate is red, and the file the red traces to.
    red: Option<(String, String)>,
    merge_commit: String,
}

#[derive(Clone)]
struct Fakes {
    forge: Arc<Mutex<FakeForge>>,
    spawns: Arc<Mutex<usize>>,
}

struct FakeLaunch(Arc<Mutex<usize>>);

impl LaunchPort for FakeLaunch {
    fn find_claude(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resolve_env(&mut self, _: &Connection, _: &str) -> anyhow::Result<HashMap<String, String>> {
        Ok(HashMap::new())
    }

    fn merge_shim(&mut self, _: &mut HashMap<String, String>, _: &str) -> anyhow::Result<()> {
        Ok(())
    }

    fn send(&mut self, _: &str, _: &serde_json::Value) -> Result<(), String> {
        *self.0.lock().unwrap() += 1;
        Ok(())
    }
}

struct FakeLanding(Arc<Mutex<FakeForge>>);

impl LandingPort for FakeLanding {
    fn remote_url(&mut self, _: &Path) -> Option<String> {
        Some(GITHUB.to_string())
    }

    fn open_request(&mut self, _: Forge, plan: &BatchPlan) -> Result<Opened, String> {
        let mut forge = self.0.lock().unwrap();
        forge.opened.push(plan.landing_branch.clone());
        Ok(Opened {
            url: format!("{PULL}{}", forge.opened.len()),
            head_sha: "a".repeat(40),
            note: None,
        })
    }

    fn run_command(&mut self, _: &str, _: &BatchPlan) -> Result<Commanded, String> {
        Err("no landing command".to_string())
    }

    fn read_landing(&mut self, _: Forge, _: &Path, branch: &str) -> Result<LandingRead, String> {
        let forge = self.0.lock().unwrap();
        let number = forge.opened.iter().position(|b| b == branch).unwrap_or(0) + 1;
        let url = format!("{PULL}{number}");
        let red = forge.red.as_ref().is_some_and(|(b, _)| b == branch);
        Ok(if red {
            LandingRead {
                request: Some(Request {
                    state: RequestState::Open,
                    url,
                    merge_commit: None,
                }),
                gate: Gate::Red("failed: gate".to_string()),
            }
        } else {
            LandingRead {
                request: Some(Request {
                    state: RequestState::Merged,
                    url,
                    merge_commit: Some(forge.merge_commit.clone()),
                }),
                gate: Gate::Green,
            }
        })
    }

    fn gate_verdict(&mut self, _: Forge, _: &Path, branch: &str) -> Option<GateVerdict> {
        let forge = self.0.lock().unwrap();
        forge
            .red
            .as_ref()
            .filter(|(b, _)| b == branch)
            .map(|(_, path)| GateVerdict {
                class: GateClass::Code,
                failing_paths: vec![path.clone()],
            })
    }

    fn story_paths(&mut self, repo: &Path, base: &str, head: &str) -> Result<Vec<String>, String> {
        Ok(git(repo, &["diff", "--name-only", base, head])
            .lines()
            .map(str::to_string)
            .collect())
    }

    fn close_request(&mut self, _: Forge, _: &Path, branch: &str) -> Result<(), String> {
        self.0.lock().unwrap().closed.push(branch.to_string());
        Ok(())
    }
}

impl Host for Fakes {
    fn launch_port(&self) -> impl LaunchPort {
        FakeLaunch(Arc::clone(&self.spawns))
    }

    fn with_story_lock<T>(&self, _: &str, work: impl FnOnce() -> T) -> T {
        work()
    }

    fn landing_port(&self) -> Option<Box<dyn LandingPort + '_>> {
        Some(Box::new(FakeLanding(Arc::clone(&self.forge))))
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

struct Run {
    db: Mutex<Connection>,
    fakes: Fakes,
    limits: Limits,
    stories: Vec<String>,
    _repo: tempfile::TempDir,
}

/// An Epic of three Stories, each with a criterion and a passing Check, that the Developer has
/// proposed and accepted. That Accept is the last thing the Developer does.
fn accepted_epic() -> Run {
    let (mut conn, human, project, repo) = seeded_git_project();
    let first = new_story(&mut conn, &project.id, &human, "Story 0");
    let mut stories = vec![first.id.clone()];
    for i in 1..3 {
        let story = create_story(&mut conn, &human, &first.epic_id, &format!("Story {i}")).unwrap();
        stories.push(story.id);
    }
    for id in &stories {
        let criterion = create_criterion(&mut conn, &human, id, "It works.").unwrap();
        set_check(&mut conn, &human, &criterion.id, "true", None).unwrap();
    }
    submit_epic_proposal(&mut conn, &human, &first.epic_id).unwrap();
    let accepted = accept_epic_proposal(&mut conn, &human, &first.epic_id).unwrap();
    assert_eq!(accepted.ready_story_ids, stories);
    assert_eq!(
        live_grant(&conn, &first.epic_id).unwrap().unwrap().id,
        accepted.grant_id
    );
    let merge_commit = git(repo.path(), &["rev-parse", "main"]);
    Run {
        db: Mutex::new(conn),
        fakes: Fakes {
            forge: Arc::new(Mutex::new(FakeForge {
                merge_commit,
                ..FakeForge::default()
            })),
            spawns: Arc::default(),
        },
        limits: Limits {
            batch_size: 3,
            ..Limits::default()
        },
        stories,
        _repo: repo,
    }
}

impl Run {
    fn tick(&self) {
        let now: Timestamp = "2026-11-28T12:00:00Z".parse().unwrap();
        tick(&self.db, &self.fakes, &self.limits, now);
    }

    /// Each running session works its Story: a commit of the Story's own file, then the hand-off,
    /// which runs the real Checks. `version` is the content written, so a second pass differs.
    fn agents_hand_off(&self, version: &str) -> usize {
        let mut conn = self.db.lock().unwrap();
        let running: Vec<(String, String)> = conn
            .prepare("SELECT id, story_id FROM sessions WHERE status = 'running' ORDER BY started_at, id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for (session_id, story_id) in &running {
            let worktree = worktree_for_story(&conn, story_id).unwrap().unwrap();
            let key = get_story(&conn, story_id).unwrap().unwrap().key;
            let dir = PathBuf::from(&worktree.path);
            std::fs::write(dir.join(format!("{key}.txt")), version).unwrap();
            git(&dir, &["add", "."]);
            git(&dir, &["commit", "-q", "-m", &format!("{key} {version}")]);
            let agent = agent_actor_id(&conn).unwrap();
            let task = add_task(&mut conn, &agent, story_id, "Write it").unwrap();
            set_task_state(&mut conn, &agent, &task.id, TaskState::Done, None).unwrap();
            hand_off(&mut conn, session_id, "Done.", "").unwrap();
            close_session(
                &mut conn,
                session_id,
                SessionStatus::Completed,
                None,
                None,
                None,
            )
            .unwrap();
        }
        running.len()
    }

    fn state(&self, story_id: &str) -> String {
        let conn = self.db.lock().unwrap();
        get_story(&conn, story_id).unwrap().unwrap().state
    }

    fn states(&self) -> Vec<String> {
        self.stories.iter().map(|id| self.state(id)).collect()
    }

    fn count(&self, sql: &str) -> i64 {
        self.db
            .lock()
            .unwrap()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    fn merged_actors(&self) -> Vec<String> {
        let conn = self.db.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT actor_id FROM events WHERE event_type = 'story.merged'")
            .unwrap();
        let actors = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        actors
    }
}

#[test]
fn an_accepted_epic_runs_batches_and_lands_with_no_other_act_of_the_developer() {
    with_scratch_worktree_root(|_| {
        let run = accepted_epic();

        run.tick();
        assert_eq!(run.states(), ["running"; 3], "the tick started every Story");
        assert_eq!(*run.fakes.spawns.lock().unwrap(), 3);
        assert_eq!(run.agents_hand_off("v1"), 3);
        assert_eq!(run.states(), ["in_review"; 3]);

        run.tick();
        assert_eq!(run.states(), ["landing"; 3], "one Batch of three landed");
        assert_eq!(run.fakes.forge.lock().unwrap().opened.len(), 1);
        assert_eq!(run.count("SELECT COUNT(*) FROM landing_stories"), 3);

        run.tick();
        assert_eq!(run.states(), ["merged"; 3]);
        assert_eq!(run.merged_actors(), [AUTOPILOT_ACTOR_ID; 3]);
        assert_eq!(
            run.count("SELECT COUNT(*) FROM batches WHERE state = 'landed'"),
            1
        );
    });
}

#[test]
fn a_red_batch_removes_the_traced_story_with_a_correction_and_the_rest_land() {
    with_scratch_worktree_root(|_| {
        let run = accepted_epic();
        run.tick();
        run.agents_hand_off("v1");
        run.tick();
        assert_eq!(run.states(), ["landing"; 3]);
        let culprit = run.stories[1].clone();
        let culprit_key = {
            let conn = run.db.lock().unwrap();
            get_story(&conn, &culprit).unwrap().unwrap().key
        };
        {
            let mut forge = run.fakes.forge.lock().unwrap();
            let first = forge.opened[0].clone();
            forge.red = Some((first, format!("{culprit_key}.txt")));
        }

        run.tick();
        {
            let forge = run.fakes.forge.lock().unwrap();
            assert_eq!(
                forge.closed,
                [forge.opened[0].clone()],
                "the red request closed"
            );
            assert_eq!(forge.opened.len(), 2, "the survivors landed again");
        }
        assert_eq!(
            run.state(&culprit),
            "running",
            "the removed Story is back for a correction"
        );
        assert_eq!(
            correction_count(&run.db.lock().unwrap(), &culprit).unwrap(),
            1
        );
        assert_eq!(
            run.count(&format!(
                "SELECT COUNT(*) FROM run_ledger WHERE kind = 'correction' AND subject_id = '{culprit}' \
                 AND actor_id = '{AUTOPILOT_ACTOR_ID}'"
            )),
            1,
            "one Correction row, written by Autopilot"
        );
        assert_eq!(
            run.count("SELECT COUNT(*) FROM run_ledger WHERE kind = 'correction'"),
            1
        );

        run.tick();
        for id in &run.stories {
            let expected = if *id == culprit { "running" } else { "merged" };
            assert_eq!(run.state(id), expected);
        }
        assert_eq!(run.merged_actors(), [AUTOPILOT_ACTOR_ID; 2]);
        assert_eq!(
            run.count(
                "SELECT COUNT(*) FROM sessions WHERE mode = 'unattended' AND status = 'running'"
            ),
            1,
            "the removed Story's new session resumed it with no click"
        );
    });
}
