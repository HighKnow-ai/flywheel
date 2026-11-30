//! Adoption (issue #2119, decisions #2091 and #2092): onboarding reads a project's open issues once
//! and adopts each into the board as a proposal, so nothing is applied before the Developer decides.
//!
//! An issue that reads as an Epic of Stories becomes an Epic Proposal: an Epic in Shaping with one
//! Story in Shaping per unchecked task-list item, waiting for the Developer's decision. Any other issue
//! becomes an Intake Proposal, as one opened on the forge later does. Four kinds are not adopted
//! (the mirror's intake skips only the first two):
//! `ready-for-human` (the owner's own dated tasks), `wayfinder` or `wayfinder:*` (maps and tickets,
//! which stay on the forge), an issue with sub-issues (a tracker), and `needs-info`, `needs-triage`
//! or `wontfix` (not ready). The pass records every decision, so a second pass adopts nothing, and the
//! Issue mirror's poll leaves a skipped issue alone.
//!
//! Outside text stays outside. Only an issue by the Developer or the project's own automation becomes
//! an Epic Proposal with its text. An outside issue that reads as an Epic is an Intake Proposal marked
//! `epic_shaped`, and its text reaches the board only as the Developer's accepted rewrite.

use anyhow::Context;
use rusqlite::{params, Connection};
use serde_json::json;

use crate::domain::actor::system_actor;
use crate::domain::epic::{create_epic_in_tx, EpicSpec};
use crate::domain::epic_proposal::submit_in_tx;
use crate::domain::intake::{already_filed, is_trusted_author};
use crate::domain::issue_mirror::{mirror_target, read_settings};
use crate::domain::issue_mirror_intake::{file_intake, issue_url};
use crate::domain::milestone::{create_milestone_in_tx, current_milestone};
use crate::domain::now;
use crate::domain::proposal_apply::{MAX_STORY_DESCRIPTION_LEN, MAX_STORY_TITLE_LEN};
use crate::domain::story::create_story_in_tx;
use crate::issue_forge::{IssueForge, IssueView, MirrorTarget, Poll, MAX_POLL_PAGES};

pub const READY_FOR_HUMAN: &str = "ready-for-human";
pub const WAYFINDER: &str = "wayfinder";
/// The Milestone an Epic Proposal goes under when the project has no open one.
pub const ADOPTED_MILESTONE: &str = "Adopted issues";

/// What the pass decided for one issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Intake,
    EpicProposal { epic_id: String },
    Skipped { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adoption {
    pub number: u64,
    pub outcome: Outcome,
}

/// Why an issue with these labels is never taken in, by adoption or by the Issue mirror's intake.
pub fn not_adopted_reason(labels: &[String]) -> Option<String> {
    labels.iter().find_map(|label| {
        let label = label.trim().to_ascii_lowercase();
        if label == READY_FOR_HUMAN {
            Some(format!(
                "labelled {READY_FOR_HUMAN}: a task for the owner, not for an agent"
            ))
        } else if label == WAYFINDER || label.starts_with("wayfinder:") {
            Some(format!(
                "labelled {label}: a map or ticket that stays on the forge"
            ))
        } else {
            None
        }
    })
}

/// Labels that say an issue is not ready to be worked. Only onboarding's adoption skips them: the
/// mirror's intake is how a new `needs-triage` issue reaches the board.
const NOT_READY_LABELS: [&str; 3] = ["needs-info", "needs-triage", "wontfix"];

/// Why onboarding's adoption skips an issue, if it does.
fn adoption_skip_reason(issue: &IssueView) -> Option<String> {
    if let Some(reason) = not_adopted_reason(&issue.labels) {
        return Some(reason);
    }
    if issue.sub_issues > 0 {
        return Some(format!(
            "has {} sub-issues: a tracker that stays on the forge",
            issue.sub_issues
        ));
    }
    issue.labels.iter().find_map(|label| {
        let label = label.trim().to_ascii_lowercase();
        NOT_READY_LABELS
            .contains(&label.as_str())
            .then(|| format!("labelled {label}: not ready to be worked"))
    })
}

/// Whether an earlier pass decided on the issue, adopting or skipping it.
pub(crate) fn adoption_decided(
    conn: &Connection,
    project_id: &str,
    number: u64,
) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM issue_adoptions WHERE project_id = ?1 AND issue_number = ?2)",
        params![project_id, number as i64],
        |r| r.get(0),
    )?)
}

/// The unchecked task-list items of an issue body, in order.
fn open_tasks(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let rest = line
                .strip_prefix("- ")
                .or_else(|| line.strip_prefix("* "))?;
            let text = rest.strip_prefix("[ ]")?.trim();
            (!text.is_empty()).then(|| text.chars().take(MAX_STORY_TITLE_LEN).collect())
        })
        .collect()
}

fn has_record(conn: &Connection, project_id: &str, number: u64) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM epics WHERE project_id = ?1 AND issue_number = ?2) \
           OR EXISTS (SELECT 1 FROM stories s JOIN epics e ON e.id = s.epic_id \
                      WHERE e.project_id = ?1 AND s.issue_number = ?2)",
        params![project_id, number as i64],
        |r| r.get(0),
    )?)
}

fn record(
    conn: &Connection,
    project_id: &str,
    number: u64,
    outcome: &str,
    reason: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO issue_adoptions (project_id, issue_number, outcome, reason, adopted_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![project_id, number as i64, outcome, reason, now()],
    )?;
    Ok(())
}

/// Every open issue the forge holds, each once.
pub fn open_issues(
    forge: &dyn IssueForge,
    target: &MirrorTarget,
) -> anyhow::Result<Vec<IssueView>> {
    let mut all: Vec<IssueView> = Vec::new();
    let mut since: Option<String> = None;
    for _ in 0..MAX_POLL_PAGES * 10 {
        let Poll::Changed { issues, more, .. } =
            forge.poll_issues(target, since.as_deref(), None)?
        else {
            break;
        };
        let next = issues.last().map(|i| i.updated_at.clone());
        for issue in issues {
            if !all.iter().any(|a| a.number == issue.number) {
                all.push(issue);
            }
        }
        match next {
            Some(next) if more && since.as_deref() != Some(next.as_str()) => since = Some(next),
            _ => break,
        }
    }
    all.retain(|i| !i.closed);
    all.sort_by_key(|i| i.number);
    Ok(all)
}

/// What adoption would do with one open issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    Intake,
    /// An Epic Proposal with one Story for each of `stories` unchecked items.
    EpicProposal {
        stories: usize,
    },
    Skipped {
        reason: String,
    },
}

/// One issue and what adoption would make of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub number: u64,
    pub title: String,
    pub plan: Plan,
}

/// The issues no earlier pass or record stands for, each with what adoption would do. Writes nothing.
pub fn plan_adoption(
    conn: &Connection,
    project_id: &str,
    issues: &[IssueView],
) -> anyhow::Result<Vec<Planned>> {
    let settings = read_settings(conn, project_id)?;
    let mut planned = Vec::new();
    for issue in issues {
        if issue.body.contains("<!-- flywheel:")
            || adoption_decided(conn, project_id, issue.number)?
            || has_record(conn, project_id, issue.number)?
            || already_filed(conn, project_id, issue.number)?
        {
            continue;
        }
        let plan = if let Some(reason) = adoption_skip_reason(issue) {
            Plan::Skipped { reason }
        } else {
            let tasks = open_tasks(&issue.body).len();
            if tasks >= 2 && is_trusted_author(&settings, &issue.author) {
                Plan::EpicProposal { stories: tasks }
            } else {
                Plan::Intake
            }
        };
        planned.push(Planned {
            number: issue.number,
            title: issue.title.clone(),
            plan,
        });
    }
    Ok(planned)
}

/// Adopt the open issues of `project_id` that no earlier pass or record stands for. Returns what this
/// pass decided, oldest number first.
pub fn adopt_open_issues(
    conn: &Connection,
    forge: &dyn IssueForge,
    project_id: &str,
) -> anyhow::Result<Vec<Adoption>> {
    let target = mirror_target(conn, project_id)?
        .context("adoption needs a project with the Issue mirror on and a GitHub repository")?;
    let issues = open_issues(forge, &target)?;
    adopt_issues(conn, project_id, &target, &issues)
}

/// [`adopt_open_issues`] over issues already read from the forge, so the board lock need not be held
/// while the forge answers.
pub fn adopt_issues(
    conn: &Connection,
    project_id: &str,
    target: &MirrorTarget,
    issues: &[IssueView],
) -> anyhow::Result<Vec<Adoption>> {
    let settings = read_settings(conn, project_id)?;
    let mut done = Vec::new();
    for planned in plan_adoption(conn, project_id, issues)? {
        let issue = issues
            .iter()
            .find(|i| i.number == planned.number)
            .context("a planned issue vanished")?;
        let outcome = match planned.plan {
            Plan::Skipped { reason } => {
                record(conn, project_id, issue.number, "skipped", Some(&reason))?;
                Outcome::Skipped { reason }
            }
            Plan::EpicProposal { .. } => {
                let tasks = open_tasks(&issue.body);
                let epic_id = propose_epic(conn, project_id, issue, &tasks)?;
                Outcome::EpicProposal { epic_id }
            }
            Plan::Intake => {
                let epic_shaped = open_tasks(&issue.body).len() >= 2;
                file_intake(
                    conn,
                    project_id,
                    &issue_url(target, issue.number),
                    &settings,
                    issue,
                    &format!(
                        "{} opened GitHub issue #{}; onboarding adopted it.",
                        issue.author, issue.number
                    ),
                    epic_shaped,
                )?;
                record(conn, project_id, issue.number, "intake", None)?;
                Outcome::Intake
            }
        };
        done.push(Adoption {
            number: issue.number,
            outcome,
        });
    }
    Ok(done)
}

/// The Epic Proposal of a trusted issue that reads as an Epic: the Epic keeps the issue's number.
fn propose_epic(
    conn: &Connection,
    project_id: &str,
    issue: &IssueView,
    tasks: &[String],
) -> anyhow::Result<String> {
    let actor = system_actor(conn)?.id;
    let tx = conn.unchecked_transaction()?;
    let milestone = match current_milestone(&tx, project_id)? {
        Some(m) => m.id,
        None => {
            create_milestone_in_tx(&tx, project_id, &actor, ADOPTED_MILESTONE, None, json!({}))?.id
        }
    };
    let spec = EpicSpec {
        problem: Some(
            issue
                .body
                .trim()
                .chars()
                .take(MAX_STORY_DESCRIPTION_LEN)
                .collect(),
        ),
        ..EpicSpec::default()
    };
    let title: String = issue
        .title
        .trim()
        .chars()
        .take(MAX_STORY_TITLE_LEN)
        .collect();
    let epic = create_epic_in_tx(
        &tx,
        &actor,
        &milestone,
        &title,
        &spec,
        json!({ "adopted_issue": issue.number }),
    )?;
    for task in tasks {
        create_story_in_tx(&tx, &actor, &epic.id, task, None, None)?;
    }
    tx.execute(
        "UPDATE epics SET issue_number = ?1 WHERE id = ?2",
        params![issue.number as i64, epic.id],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO mirror_synced (record_id, record_kind, project_id, content, label) \
         VALUES (?1, 'epic', ?2, '', '')",
        params![epic.id, project_id],
    )?;
    submit_in_tx(&tx, &actor, &epic.id)?;
    tx.execute(
        "INSERT INTO issue_adoptions (project_id, issue_number, outcome, adopted_at) \
         VALUES (?1, ?2, 'epic', ?3)",
        params![project_id, issue.number as i64, now()],
    )?;
    tx.commit()?;
    Ok(epic.id)
}
