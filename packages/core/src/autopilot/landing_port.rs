//! The real [`LandingPort`]: git for the landing branch, the forge CLI for the request and its gate,
//! and the project's shell for a landing command.

use std::path::Path;
use std::time::Duration;

use super::batch::{BatchPlan, BatchStory, Commanded, LandingPort, LandingRead, LaneRead, Opened};
use crate::check_runner::{login_shell, run_in_shell, ShellOutcome};
use crate::domain::story_lane::{one_way_path, RiskLane};
use crate::forge::{last_line, Forge, ForgeCli, GateVerdict};
use crate::git;

/// The longest a lane command may run.
const LANE_COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

/// The longest a landing command may run.
const LANDING_COMMAND_TIMEOUT: Duration = Duration::from_secs(15 * 60);

pub struct GitForgePort {
    cli: ForgeCli,
}

impl GitForgePort {
    pub fn new(cli: ForgeCli) -> Self {
        Self { cli }
    }
}

/// Create `branch` at `base` in a scratch worktree, merge each Story's head onto it in order, and
/// return the branch's head. The scratch worktree is removed whether or not a merge conflicted.
pub fn build_landing_branch(
    repo: &Path,
    base: &str,
    branch: &str,
    stories: &[BatchStory],
) -> anyhow::Result<String> {
    let path = git::worktree_root_from_env().join(branch.replace('/', "-"));
    git::worktree_add(repo, &path, branch, base)?;
    let merged = (|| {
        for story in stories {
            let message = format!("Merge {}: {}", story.key, story.title);
            git::merge_no_ff(&path, &story.head, &message)?;
        }
        git::rev_parse_commit(&path, "HEAD")
    })();
    if let Err(e) = git::worktree_remove(repo, &path) {
        eprintln!("autopilot: could not remove the landing worktree of {branch}: {e:#}");
    }
    merged
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

impl LandingPort for GitForgePort {
    fn remote_url(&mut self, repo: &Path) -> Option<String> {
        git::remote_url(repo, "origin").ok().flatten()
    }

    fn open_request(&mut self, forge: Forge, plan: &BatchPlan) -> Result<Opened, String> {
        self.cli
            .ensure_ready(forge, &plan.repo)
            .map_err(|e| e.to_string())?;
        let head =
            build_landing_branch(&plan.repo, &plan.base, &plan.landing_branch, &plan.stories)
                .map_err(|e| format!("the landing branch could not be built: {e:#}"))?;
        git::push_branch(&plan.repo, "origin", &plan.landing_branch)
            .map_err(|e| format!("{} was not pushed: {e}", plan.landing_branch))?;
        let opened = self
            .cli
            .open_request(
                forge,
                &plan.repo,
                &plan.base,
                &plan.landing_branch,
                &plan.title,
                &plan.body,
                &plan.method,
            )
            .map_err(|e| e.to_string())?;
        Ok(Opened {
            url: opened.url,
            head_sha: head,
            note: opened.auto_merge_problem,
        })
    }

    /// The command gets each Story as `key=branch@worktree` after its own text, which is what
    /// `hk adapter land --stories` takes, and the same list in `FLYWHEEL_BATCH_STORIES`. It may print
    /// one JSON line with `batch_record.branch`, the branch it landed.
    fn run_command(&mut self, command: &str, plan: &BatchPlan) -> Result<Commanded, String> {
        let stories: Vec<String> = plan
            .stories
            .iter()
            .map(|s| format!("{}={}@{}", s.key, s.branch, s.worktree_path))
            .collect();
        let line = format!(
            "{command} {}",
            stories
                .iter()
                .map(|s| quote(s))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let list = stories.join("\n");
        let run = run_in_shell(
            &login_shell(),
            &[],
            &[
                ("FLYWHEEL_BATCH_STORIES", Path::new(&list)),
                ("FLYWHEEL_BASE_BRANCH", Path::new(&plan.base)),
            ],
            &plan.repo,
            &line,
            LANDING_COMMAND_TIMEOUT,
        )
        .map_err(|_| "The landing command could not be started.".to_string())?;
        match run.outcome {
            ShellOutcome::Exited(Some(0)) => {}
            ShellOutcome::Exited(code) => {
                return Err(format!(
                    "The landing command `{command}` ended with {}. Last line: {}",
                    code.map_or("a signal".to_string(), |c| format!("exit status {c}")),
                    last_line(run.output_tail.as_bytes())
                ))
            }
            ShellOutcome::TimedOut => {
                return Err(format!(
                    "The landing command `{command}` did not end in {} minutes and was stopped.",
                    LANDING_COMMAND_TIMEOUT.as_secs() / 60
                ))
            }
        }
        let branch = run
            .output_tail
            .lines()
            .rev()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
            .find_map(|v| {
                v.pointer("/batch_record/branch")
                    .and_then(|b| b.as_str())
                    .map(str::to_string)
            });
        Ok(Commanded { branch })
    }

    /// The command gets `<base>...<head>` after its own text and prints one JSON line with `lane` and
    /// `rule`, which is what `hk adapter lane` does.
    fn read_lane(
        &mut self,
        repo: &Path,
        command: &str,
        base: &str,
        head: &str,
    ) -> Result<LaneRead, String> {
        let line = format!("{command} {}", quote(&format!("{base}...{head}")));
        run_lane_command(repo, command, &line)
    }

    /// The command gets `--paths` and the paths after its own text, as `hk adapter lane --paths` takes
    /// them.
    fn read_paths_lane(
        &mut self,
        repo: &Path,
        command: &str,
        paths: &[String],
    ) -> Result<LaneRead, String> {
        let quoted: Vec<String> = paths.iter().map(|p| quote(p)).collect();
        let line = format!("{command} --paths {}", quoted.join(" "));
        run_lane_command(repo, command, &line)
    }

    fn read_landing(
        &mut self,
        forge: Forge,
        repo: &Path,
        branch: &str,
    ) -> Result<LandingRead, String> {
        let request = self
            .cli
            .request_for_branch(forge, repo, branch)
            .map_err(|e| e.to_string())?;
        let gate = self
            .cli
            .request_gate(forge, repo, branch)
            .map_err(|e| e.to_string())?;
        Ok(LandingRead { request, gate })
    }

    fn gate_verdict(&mut self, forge: Forge, repo: &Path, branch: &str) -> Option<GateVerdict> {
        self.cli.request_verdict(forge, repo, branch)
    }

    fn story_paths(&mut self, repo: &Path, base: &str, head: &str) -> Result<Vec<String>, String> {
        let out = git::git_output_at(
            repo,
            &[
                "diff",
                "--no-renames",
                "--name-only",
                &format!("{base}...{head}"),
            ],
        )
        .map_err(|e| format!("{e:#}"))?;
        if !out.status.success() {
            return Err(last_line(&out.stderr));
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn one_way_path(
        &mut self,
        repo: &Path,
        base: &str,
        head: &str,
    ) -> Result<Option<String>, String> {
        let paths = self.story_paths(repo, base, head)?;
        Ok(one_way_path(&paths).map(str::to_string))
    }

    fn rerun_gate(&mut self, forge: Forge, repo: &Path, branch: &str) -> Result<(), String> {
        self.cli
            .rerun_gate(forge, repo, branch)
            .map_err(|e| e.to_string())
    }

    fn close_request(&mut self, forge: Forge, repo: &Path, branch: &str) -> Result<(), String> {
        self.cli
            .close_request(forge, repo, branch)
            .map_err(|e| e.to_string())
    }
}

/// Run a lane command line in `repo` and read its one JSON line.
fn run_lane_command(repo: &Path, command: &str, line: &str) -> Result<LaneRead, String> {
    let run = run_in_shell(&login_shell(), &[], &[], repo, line, LANE_COMMAND_TIMEOUT)
        .map_err(|_| "The lane command could not be started.".to_string())?;
    match run.outcome {
        ShellOutcome::Exited(Some(0)) => {}
        ShellOutcome::Exited(code) => {
            return Err(format!(
                "The lane command `{command}` ended with {}. Last line: {}",
                code.map_or("a signal".to_string(), |c| format!("exit status {c}")),
                last_line(run.output_tail.as_bytes())
            ))
        }
        ShellOutcome::TimedOut => {
            return Err(format!(
                "The lane command `{command}` did not end in {} seconds and was stopped.",
                LANE_COMMAND_TIMEOUT.as_secs()
            ))
        }
    }
    parse_lane(&run.output_tail)
        .ok_or_else(|| format!("The lane command `{command}` printed no JSON line with a lane."))
}

/// The last line of `output` that is a JSON object with a `lane` of `contained`, `wide` or `one-way`.
fn parse_lane(output: &str) -> Option<LaneRead> {
    output.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let lane = RiskLane::parse(value.get("lane")?.as_str()?)?;
        let rule = value
            .get("rule")
            .and_then(|r| r.as_str())
            .unwrap_or_default()
            .to_string();
        Some(LaneRead { lane, rule })
    })
}
