//! What the Conventions find (issue #2119): a finding per breach, per Story and per project. A
//! finding is a report line for a Story's review and for the retro pass's input; nothing here blocks
//! a merge. A Convention the project has turned off, or does not hold, finds nothing.

use std::path::Path;

use rusqlite::{params, Connection};
use serde::Serialize;

use crate::domain::acceptance_criterion::criteria_for_story;
use crate::domain::check::check_for_criterion;
use crate::domain::convention::{is_active, Convention};
use crate::domain::convention_adr::{adr_folder, enforcer_exists, read_adrs};
use crate::domain::worktree::worktree_for_story;
use crate::git::git_at;
use crate::git_hooks::TRAILER_STORY_KEY;

/// One breach of a Convention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub convention: Convention,
    /// What breaks it: a criterion's id, a commit's short hash, `pull request`, or an ADR's path.
    pub subject: String,
    pub message: String,
}

/// Whether an issue exists on the forge. `None` when the forge cannot say, which is no finding.
pub trait IssueLookup {
    fn exists(&self, number: u64) -> Option<bool>;
}

impl<F: Fn(u64) -> Option<bool>> IssueLookup for F {
    fn exists(&self, number: u64) -> Option<bool> {
        self(number)
    }
}

/// The issue numbers a message cites with `Refs #N` or `Closes #N`, and whether it carries the
/// Story trailer, which cites the Story without a number.
pub fn citations(message: &str) -> (Vec<u64>, bool) {
    let mut numbers = Vec::new();
    let mut trailer = false;
    for line in message.lines() {
        let line = line.trim();
        let lower = line.to_lowercase();
        if lower.starts_with(&format!("{}:", TRAILER_STORY_KEY.to_lowercase())) {
            trailer = true;
        }
        let keyword = ["refs", "closes"].iter().find(|k| {
            lower
                .strip_prefix(**k)
                .is_some_and(|r| r.starts_with([':', ' ']))
        });
        if keyword.is_none() {
            continue;
        }
        for word in line.split(|c: char| c.is_whitespace() || c == ',') {
            if let Some(n) = word.strip_prefix('#').and_then(|d| d.parse().ok()) {
                numbers.push(n);
            }
        }
    }
    (numbers, trailer)
}

/// The Story's findings. `request_text` is the title and body of its pull request, when it has one.
/// Commits are those of the Story's branch since its base; a Story with no worktree has none.
pub fn story_findings(
    conn: &Connection,
    story_id: &str,
    request_text: Option<&str>,
    issues: &dyn IssueLookup,
) -> anyhow::Result<Vec<Finding>> {
    let project_id: String = conn.query_row(
        "SELECT project_id FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    let mut found = Vec::new();
    if is_active(conn, &project_id, Convention::CriterionCheck)? {
        for criterion in criteria_for_story(conn, story_id)? {
            if check_for_criterion(conn, &criterion.id)?.is_none() {
                found.push(Finding {
                    convention: Convention::CriterionCheck,
                    subject: criterion.id,
                    message: format!("the criterion has no Check: {}", criterion.statement),
                });
            }
        }
    }
    if is_active(conn, &project_id, Convention::IssueArtefact)? {
        let mut artefacts = Vec::new();
        if let Some(worktree) = worktree_for_story(conn, story_id)? {
            let repo: String = conn.query_row(
                "SELECT repo_path FROM projects WHERE id = ?1",
                params![project_id],
                |r| r.get(0),
            )?;
            for (sha, message) in
                story_commits(Path::new(&repo), &worktree.base_branch, &worktree.branch)?
            {
                artefacts.push((sha[..sha.len().min(9)].to_string(), message));
            }
        }
        if let Some(text) = request_text {
            artefacts.push(("pull request".to_string(), text.to_string()));
        }
        for (subject, message) in artefacts {
            let (numbers, trailer) = citations(&message);
            if numbers.is_empty() && !trailer {
                found.push(Finding {
                    convention: Convention::IssueArtefact,
                    subject: subject.clone(),
                    message: "cites no issue: it has no `Refs #N`, `Closes #N` or Story trailer"
                        .into(),
                });
            }
            for n in numbers {
                if issues.exists(n) == Some(false) {
                    found.push(Finding {
                        convention: Convention::IssueArtefact,
                        subject: subject.clone(),
                        message: format!("cites #{n}, which does not exist"),
                    });
                }
            }
        }
    }
    Ok(found)
}

/// `(hash, message)` of each non-merge commit on `branch` that `base` lacks, oldest first.
fn story_commits(repo: &Path, base: &str, branch: &str) -> anyhow::Result<Vec<(String, String)>> {
    let range = format!("{base}..{branch}");
    let out = git_at(
        repo,
        &[
            "log",
            "--no-merges",
            "--reverse",
            "--format=%H%x1f%B%x1e",
            &range,
        ],
    )?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\x1e')
        .filter_map(|record| record.trim().split_once('\x1f'))
        .map(|(sha, message)| (sha.to_string(), message.to_string()))
        .collect())
}

/// The project's findings that no Story owns: decision ↔ test, read from the repo's ADRs.
pub fn project_findings(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<Finding>> {
    let mut found = Vec::new();
    if !is_active(conn, project_id, Convention::DecisionTest)? {
        return Ok(found);
    }
    let repo_path: String = conn.query_row(
        "SELECT repo_path FROM projects WHERE id = ?1",
        params![project_id],
        |r| r.get(0),
    )?;
    let repo = Path::new(&repo_path);
    let Some(folder) = adr_folder(repo) else {
        return Ok(found);
    };
    for adr in read_adrs(repo, &folder)? {
        if adr.exempt {
            continue;
        }
        let mut finding = |message: String| {
            found.push(Finding {
                convention: Convention::DecisionTest,
                subject: adr.path.clone(),
                message,
            })
        };
        if adr.enforcers.is_empty() {
            finding(
                "names no test or check that keeps it, and is not marked `enforceable: false`"
                    .into(),
            );
        }
        for enforcer in &adr.enforcers {
            if let Err(missing) = enforcer_exists(repo, &folder, enforcer) {
                finding(format!("names an enforcer that is missing: {missing}"));
            }
        }
    }
    Ok(found)
}
