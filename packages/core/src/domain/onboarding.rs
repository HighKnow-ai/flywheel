//! Onboarding (issue #2119, decision #2092): a guided flow that ends in one dry-run report the
//! Developer accepts. Autopilot stays off until then.
//!
//! The flow has three steps, so no board lock is held while git, a shell or the forge answers:
//!
//! 1. [`inputs`] reads what the board holds that the next step needs.
//! 2. [`read_outside`] reads the repository, its remote, the adapter's commands and the forge.
//! 3. [`dry_run`] builds the [`OnboardingReport`] from the board and those readings. It writes nothing.
//!
//! [`accept_onboarding`] is the Developer's one act (`Act::Shape`). It builds the report again, refuses
//! when its digest is not the one the Developer saw, then applies exactly what the report listed as
//! pending: it stores the Conventions, writes the hook scripts and creates the hook Story, adopts the
//! listed issues and writes the adapter settings and the default branch. A second dry run lists
//! nothing pending.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::check_runner::{login_shell, run_in_shell, ShellOutcome};
use crate::domain::adapter_config::{
    adapter_differs, apply_project_facts, read_project_facts, AdapterRead, ProjectFacts,
    ADAPTER_FILE,
};
use crate::domain::authority::{require, Act, Record};
use crate::domain::convention::{conventions_for_project, discover_conventions, Convention};
use crate::domain::convention_adr::{adr_folder, read_adrs};
use crate::domain::hook_state::{folder_note, read_hook_wiring, HookWiring};
use crate::domain::hook_wiring::{
    create_hook_story, detect_hook_manager, HookManager, HOOK_STORY_TITLE,
};
use crate::domain::issue_adoption::{adopt_issues, open_issues, plan_adoption, Plan};
use crate::domain::issue_mirror::mirror_target;
use crate::domain::permission_rule::rules_for_project;
use crate::domain::session_kind::SessionKind;
use crate::domain::session_policy::{decide, Answer, Mode, Request};
use crate::domain::shape_check::{shape_check, shape_input_for_story, ShapeCheck};
use crate::domain::story_lane::{parse_lane_output, story_lane, RiskLane};
use crate::domain::{now, record_event, EventScope};
use crate::git_hooks::hooks_dir_for_repo;
use crate::ids::new_id;
use crate::issue_forge::{IssueForge, IssueView, MirrorTarget};

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// Runs one command line of the adapter in the repository and returns what it printed.
pub trait AdapterProbe {
    fn run(&self, repo: &Path, line: &str) -> Result<String, String>;
}

/// The real probe: the login shell, a time limit, no input.
pub struct ShellProbe;

impl AdapterProbe for ShellProbe {
    fn run(&self, repo: &Path, line: &str) -> Result<String, String> {
        let run = run_in_shell(&login_shell(), &[], &[], repo, line, PROBE_TIMEOUT)
            .map_err(|e| format!("could not be started: {e}"))?;
        match run.outcome {
            ShellOutcome::Exited(Some(0)) => Ok(run.output_tail),
            ShellOutcome::Exited(code) => Err(format!(
                "ended with {}",
                code.map_or("a signal".to_string(), |c| format!("exit status {c}"))
            )),
            ShellOutcome::TimedOut => Err(format!(
                "did not end in {} seconds",
                PROBE_TIMEOUT.as_secs()
            )),
        }
    }
}

/// What the board holds that the outside readings need.
#[derive(Debug, Clone)]
pub struct Inputs {
    pub project_id: String,
    pub repo: PathBuf,
    pub stored_branch: String,
    pub target: Option<MirrorTarget>,
}

pub fn inputs(conn: &Connection, project_id: &str) -> anyhow::Result<Inputs> {
    let (repo, stored_branch): (String, String) = conn
        .query_row(
            "SELECT repo_path, default_branch FROM projects WHERE id = ?1",
            params![project_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .with_context(|| format!("project {project_id:?} not found"))?;
    Ok(Inputs {
        project_id: project_id.to_string(),
        repo: PathBuf::from(repo),
        stored_branch,
        target: mirror_target(conn, project_id)?,
    })
}

/// One line of the adapter's self-test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfTestLine {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

/// Everything read from the repository, the remote, the adapter and the forge.
#[derive(Debug, Clone)]
pub struct Outside {
    pub facts: ProjectFacts,
    pub self_test: Vec<SelfTestLine>,
    pub issues: Vec<IssueView>,
    /// Why the open issues were not read, when they were not.
    pub issues_note: Option<String>,
    pub hook_wiring: HookWiring,
    /// Set when the project is a folder of a larger repository.
    pub folder_note: Option<String>,
}

/// Read the repository, the remote, the adapter's commands and the open issues. No connection.
pub fn read_outside(inputs: &Inputs, forge: &dyn IssueForge, probe: &dyn AdapterProbe) -> Outside {
    let facts = read_project_facts(&inputs.repo, &inputs.stored_branch);
    let self_test = match &facts.adapter {
        AdapterRead::Found(config) => self_test(&inputs.repo, config, probe),
        _ => vec![],
    };
    let (issues, issues_note) = match &inputs.target {
        None => (
            vec![],
            Some("The Issue mirror is off or the project has no GitHub repository.".to_string()),
        ),
        Some(target) => match open_issues(forge, target) {
            Ok(issues) => (issues, None),
            Err(e) => (
                vec![],
                Some(format!("The open issues were not read: {e:#}")),
            ),
        },
    };
    Outside {
        facts,
        self_test,
        issues,
        issues_note,
        hook_wiring: read_hook_wiring(&inputs.project_id, &inputs.repo),
        folder_note: folder_note(&inputs.repo),
    }
}

fn self_test(
    repo: &Path,
    config: &crate::domain::adapter_config::AdapterConfig,
    probe: &dyn AdapterProbe,
) -> Vec<SelfTestLine> {
    let line = |name: &str, result: Result<String, String>| match result {
        Ok(detail) => SelfTestLine {
            name: name.to_string(),
            ok: true,
            detail,
        },
        Err(detail) => SelfTestLine {
            name: name.to_string(),
            ok: false,
            detail,
        },
    };
    let entry = probe.run(repo, &config.entry).and_then(|out| {
        let last_json = out
            .lines()
            .rev()
            .find_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok());
        match last_json {
            Some(serde_json::Value::Object(_)) => Ok("printed JSON".to_string()),
            _ => Err("printed no JSON".to_string()),
        }
    });
    let paths_line = format!("{} --paths '{ADAPTER_FILE}'", config.lane);
    let lane = probe.run(repo, &paths_line).and_then(|out| {
        parse_lane_output(&out)
            .map(|(lane, _)| format!("read {} for {ADAPTER_FILE}", lane.as_str()))
            .ok_or_else(|| "printed no JSON line with a lane".to_string())
    });
    let program = config.landing.split_whitespace().next().unwrap_or("");
    let landing = probe
        .run(repo, &format!("command -v '{}'", program.replace('\'', "")))
        .map(|_| format!("`{program}` is found; the command itself lands, so it is not run"))
        .map_err(|_| format!("`{program}` is not found"));
    vec![
        line(&format!("entry `{}`", config.entry), entry),
        line(&format!("lane `{}`", config.lane), lane),
        line(&format!("landing `{}`", config.landing), landing),
    ]
}

/// What the project's sessions get for one kind of session and mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxRow {
    pub session: String,
    pub mode: String,
    pub tool: String,
    pub question: String,
    pub gated: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxReport {
    pub rows: Vec<SandboxRow>,
    /// The "always allow" rules the project already holds.
    pub standing_rules: usize,
}

fn answer_word(answer: Answer) -> &'static str {
    match answer {
        Answer::Ask => "asks you",
        Answer::Deny => "refused",
        Answer::Park => "parks the Story",
    }
}

fn sandbox_report(conn: &Connection, project_id: &str) -> anyhow::Result<SandboxReport> {
    let mut rows = Vec::new();
    for (kind, name) in [
        (SessionKind::Story, "Story"),
        (SessionKind::Shaping, "shaping"),
    ] {
        for mode in Mode::ALL {
            if kind == SessionKind::Shaping && mode == Mode::Unattended {
                continue;
            }
            let word = |request| answer_word(decide(kind, mode, request)).to_string();
            rows.push(SandboxRow {
                session: name.to_string(),
                mode: mode.as_str().to_string(),
                tool: word(Request::Tool),
                question: word(Request::Question),
                gated: word(Request::Gated),
            });
        }
    }
    Ok(SandboxReport {
        rows,
        standing_rules: rules_for_project(conn, project_id)?.len(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConventionLine {
    pub title: String,
    pub enabled: bool,
    /// Onboarding would store it.
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConventionsReport {
    pub lines: Vec<ConventionLine>,
    pub adr_folder: Option<String>,
    pub exempt_adrs: usize,
}

fn conventions_report(conn: &Connection, inputs: &Inputs) -> anyhow::Result<ConventionsReport> {
    let held = conventions_for_project(conn, &inputs.project_id)?;
    let folder = adr_folder(&inputs.repo);
    let mut lines = Vec::new();
    for convention in Convention::ALL {
        let stored = held.iter().find(|h| h.convention == convention);
        if stored.is_none() && convention == Convention::DecisionTest && folder.is_none() {
            continue;
        }
        lines.push(ConventionLine {
            title: convention.title().to_string(),
            enabled: stored.is_none_or(|s| s.enabled),
            pending: stored.is_none(),
        });
    }
    let exempt_adrs = match &folder {
        Some(folder) => read_adrs(&inputs.repo, folder)?
            .iter()
            .filter(|a| a.exempt)
            .count(),
        None => 0,
    };
    Ok(ConventionsReport {
        lines,
        adr_folder: folder,
        exempt_adrs,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HookReport {
    pub manager: String,
    pub location: String,
    pub hooks_dir: Option<String>,
    pub story_title: String,
    /// How Flywheel's hooks already run, when they do.
    pub wired: Option<String>,
    /// Why Flywheel's hooks are not installed and no Story can wire them.
    pub note: Option<String>,
    /// The Story is not on the board yet, and the hooks are not wired.
    pub pending: bool,
}

fn hook_report(
    conn: &Connection,
    inputs: &Inputs,
    outside: &Outside,
) -> anyhow::Result<HookReport> {
    let (manager, location) = detect_hook_manager(&inputs.repo);
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM stories WHERE project_id = ?1 AND title = ?2 AND state != 'dropped')",
        params![inputs.project_id, HOOK_STORY_TITLE],
        |r| r.get(0),
    )?;
    let (wired, note, pending) = match &outside.hook_wiring {
        HookWiring::Wired(how) => (Some(how.clone()), None, false),
        HookWiring::Unwired(note) if manager == HookManager::PlainGit => {
            (None, note.clone(), false)
        }
        HookWiring::Unwired(_) => (None, None, !exists),
    };
    Ok(HookReport {
        manager: manager.as_str().to_string(),
        location,
        hooks_dir: hooks_dir_for_repo(&inputs.project_id)
            .ok()
            .map(|d| d.display().to_string()),
        story_title: HOOK_STORY_TITLE.to_string(),
        wired,
        note,
        pending,
    })
}

/// One Story as Autopilot would meet it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkLine {
    pub key: String,
    pub title: String,
    pub lane: String,
    /// Autopilot could take it.
    pub takeable: bool,
    /// Why it would not take it, in words.
    pub refusals: Vec<String>,
}

fn work_report(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<WorkLine>> {
    let mut stmt = conn.prepare(
        "SELECT id, key, title, prepare_only FROM stories \
         WHERE project_id = ?1 AND state IN ('shaping', 'ready') ORDER BY key",
    )?;
    let stories = stmt
        .query_map(params![project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut lines = Vec::new();
    for (id, key, title, prepare_only) in stories {
        let mut refusals = match shape_check(&shape_input_for_story(conn, &id)?) {
            ShapeCheck::Pass => vec![],
            ShapeCheck::Refused(reasons) => reasons.iter().map(|r| r.words()).collect(),
        };
        let lane = story_lane(conn, &id)?.map_or(RiskLane::Contained, |l| l.lane);
        if lane == RiskLane::OneWay {
            refusals.push("Its Risk lane is one-way: only you merge it.".to_string());
        }
        if prepare_only {
            refusals.push("It is prepare-only: Autopilot never merges it.".to_string());
        }
        lines.push(WorkLine {
            key,
            title,
            lane: lane.as_str().to_string(),
            takeable: refusals.is_empty(),
            refusals,
        });
    }
    Ok(lines)
}

/// What adoption would make of one open issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptionLine {
    pub number: u64,
    pub title: String,
    pub becomes: String,
    pub skipped: bool,
}

fn adoption_report(
    conn: &Connection,
    project_id: &str,
    outside: &Outside,
) -> anyhow::Result<Vec<AdoptionLine>> {
    Ok(plan_adoption(conn, project_id, &outside.issues)?
        .into_iter()
        .map(|p| {
            let (becomes, skipped) = match p.plan {
                Plan::Intake => ("an Intake Proposal".to_string(), false),
                Plan::EpicProposal { stories } => {
                    (format!("an Epic Proposal with {stories} Stories"), false)
                }
                Plan::Skipped { reason } => (format!("not adopted: {reason}"), true),
            };
            AdoptionLine {
                number: p.number,
                title: p.title,
                becomes,
                skipped,
            }
        })
        .collect())
}

const NO_ADAPTER_LANDING: &str = "Without an adapter the project lands by pull request through the forge, or by the landing command set in the project's settings.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterReport {
    /// `absent`, `found` or `refused`.
    pub state: String,
    pub refused: Option<String>,
    pub self_test: Vec<SelfTestLine>,
    /// What the project does without an adapter file, when it has none.
    pub note: Option<String>,
    /// Accept would write the file's commands to the project.
    pub pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchReport {
    pub default_branch: Option<String>,
    /// Why the remote's default branch was not read, when the read failed.
    pub note: Option<String>,
    pub pending: bool,
}

/// The dry-run report. `digest` identifies what Accept would apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingReport {
    pub adapter: AdapterReport,
    pub branch: BranchReport,
    pub sandbox: SandboxReport,
    pub conventions: ConventionsReport,
    pub hooks: HookReport,
    /// The project is a folder of a larger repository. A note only: it is not in the digest.
    pub folder_note: Option<String>,
    pub work: Vec<WorkLine>,
    pub adoption: Vec<AdoptionLine>,
    pub issues_note: Option<String>,
    pub digest: String,
    /// Nothing is left for Accept to apply.
    pub nothing_new: bool,
}

/// Build the report. Writes nothing.
pub fn dry_run(
    conn: &Connection,
    inputs: &Inputs,
    outside: &Outside,
) -> anyhow::Result<OnboardingReport> {
    let project_id = inputs.project_id.as_str();
    let (state, refused, adapter_pending) = match &outside.facts.adapter {
        AdapterRead::Absent => ("absent", None, false),
        AdapterRead::Refused(reason) => ("refused", Some(reason.clone()), false),
        AdapterRead::Found(config) => ("found", None, adapter_differs(conn, project_id, config)?),
    };
    let branch_pending = outside
        .facts
        .default_branch
        .as_deref()
        .is_some_and(|b| b != inputs.stored_branch);
    let conventions = conventions_report(conn, inputs)?;
    let hooks = hook_report(conn, inputs, outside)?;
    let adoption = adoption_report(conn, project_id, outside)?;

    let pending = serde_json::json!({
        "adapter": match &outside.facts.adapter {
            AdapterRead::Found(c) if adapter_pending => serde_json::json!([c.entry, c.landing, c.lane]),
            _ => serde_json::Value::Null,
        },
        "branch": outside.facts.default_branch.as_ref().filter(|_| branch_pending),
        "conventions": conventions.lines.iter().filter(|l| l.pending).map(|l| &l.title).collect::<Vec<_>>(),
        "hooks": hooks.pending.then_some((&hooks.manager, &hooks.location)),
        "adoption": adoption.iter().map(|a| (a.number, &a.becomes)).collect::<Vec<_>>(),
    });
    let nothing_new = !adapter_pending
        && !branch_pending
        && conventions.lines.iter().all(|l| !l.pending)
        && !hooks.pending
        && adoption.is_empty();
    Ok(OnboardingReport {
        adapter: AdapterReport {
            state: state.to_string(),
            refused,
            self_test: outside.self_test.clone(),
            note: (state == "absent").then(|| NO_ADAPTER_LANDING.to_string()),
            pending: adapter_pending,
        },
        branch: BranchReport {
            default_branch: outside.facts.default_branch.clone(),
            note: outside.facts.default_branch_note.clone(),
            pending: branch_pending,
        },
        sandbox: sandbox_report(conn, project_id)?,
        conventions,
        hooks,
        folder_note: outside.folder_note.clone(),
        work: work_report(conn, project_id)?,
        adoption,
        issues_note: outside.issues_note.clone(),
        digest: digest_of(&pending.to_string()),
        nothing_new,
    })
}

/// FNV-1a, 64 bits, in hex: a name for what a report showed, not a secret.
fn digest_of(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// What Accept applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub summary: String,
}

/// The Developer accepts the report whose digest is `seen_digest`. `write_hooks` writes Flywheel's two
/// hook scripts for the project and returns their directory.
pub fn accept_onboarding(
    conn: &mut Connection,
    actor_id: &str,
    inputs: &Inputs,
    outside: &Outside,
    seen_digest: &str,
    write_hooks: &dyn Fn(&str) -> anyhow::Result<PathBuf>,
) -> anyhow::Result<Accepted> {
    require(conn, actor_id, Act::Shape, Record::None)?;
    let project_id = inputs.project_id.as_str();
    let report = dry_run(conn, inputs, outside)?;
    anyhow::ensure!(
        report.digest == seen_digest,
        "The project changed since the report was made. Read the new report, then accept it."
    );
    let mut applied: Vec<String> = Vec::new();
    if report.conventions.lines.iter().any(|l| l.pending) {
        discover_conventions(conn, project_id)?;
        applied.push("stored the Conventions".to_string());
    }
    if report.hooks.pending {
        let dir = write_hooks(project_id)?;
        create_hook_story(
            conn,
            actor_id,
            project_id,
            &inputs.repo,
            &dir.display().to_string(),
        )?;
        applied.push("wrote the hook scripts and created the hook Story".to_string());
    }
    if let Some(target) = inputs
        .target
        .as_ref()
        .filter(|_| !report.adoption.is_empty())
    {
        let done = adopt_issues(conn, project_id, target, &outside.issues)?;
        applied.push(format!("decided on {} open issues", done.len()));
    }
    if report.adapter.pending || report.branch.pending {
        let facts = ProjectFacts {
            adapter: if report.adapter.pending {
                outside.facts.adapter.clone()
            } else {
                AdapterRead::Absent
            },
            default_branch: outside
                .facts
                .default_branch
                .clone()
                .filter(|_| report.branch.pending),
            default_branch_note: None,
        };
        apply_project_facts(conn, actor_id, project_id, &facts)?;
        applied.push("wrote the adapter settings and the default branch".to_string());
    }
    let summary = if applied.is_empty() {
        "nothing to apply".to_string()
    } else {
        applied.join("; ")
    };
    let at = now();
    let id = new_id();
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO onboarding_acceptances (id, project_id, actor_id, accepted_at, digest, summary) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, project_id, actor_id, at, report.digest, summary],
    )?;
    record_event(
        &tx,
        project_id,
        "project",
        project_id,
        EventScope::default(),
        actor_id,
        "project.onboarding_accepted",
        &serde_json::json!({
            "label": format!("Accepted the onboarding report: {summary}"),
            "digest": report.digest,
        }),
        &at,
    )?;
    tx.commit()?;
    Ok(Accepted { summary })
}
