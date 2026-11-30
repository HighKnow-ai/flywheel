//! Checks and their runs (docs/mvp-spec.md §4.4).
//!
//! A Check is a shell command attached to one Acceptance criterion, run from the project's root;
//! exit 0 passes and the timeout defaults to ten minutes. Only the developer edits a Check: the
//! Story agent can neither change nor delete one, so [`set_check`] and [`remove_check`] refuse any
//! actor but a human.
//!
//! A run of record is tied to the commit it ran against. "Not run" is the absence of a current run,
//! and editing a Check resets it to not run: a run that started before the Check's last edit is not
//! its current result. Whether a result is stale (the branch moved since) is decided against the
//! branch head by the caller, never stored. An accepted Amend criterion that keeps its Check marks
//! the last run stale too (issue #163): `checks.stale_since` says when, and a run that started
//! before it is stale whatever the branch head. A run is a Check row of the Run ledger
//! (`domain::run_ledger`, ADR 47), which nothing updates or deletes.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

use crate::domain::authority::{require, Act, Record};
use crate::domain::run_ledger::{self, CheckEvidence, NewRun, RunKind, Subject};
use crate::domain::{now, record_event, EventScope};
use crate::ids::new_id;

/// The default Check timeout: ten minutes.
pub const DEFAULT_TIMEOUT_SECS: i64 = 600;

/// A `checks` row.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub id: String,
    pub criterion_id: String,
    pub command: String,
    pub timeout_secs: i64,
}

fn row_to_check(row: &Row) -> rusqlite::Result<Check> {
    Ok(Check {
        id: row.get(0)?,
        criterion_id: row.get(1)?,
        command: row.get(2)?,
        timeout_secs: row.get(3)?,
    })
}

/// What a Check's latest run said. `TimedOut` is its own result, never shown as failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckResult {
    NotRun,
    Passed,
    Failed,
    TimedOut,
}

impl CheckResult {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckResult::NotRun => "not_run",
            CheckResult::Passed => "passed",
            CheckResult::Failed => "failed",
            CheckResult::TimedOut => "timed_out",
        }
    }
}

impl CheckResult {
    /// Parse a stored result; `not_run` is never stored.
    fn parse_stored(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "passed" => CheckResult::Passed,
            "failed" => CheckResult::Failed,
            "timed_out" => CheckResult::TimedOut,
            other => anyhow::bail!("unknown Check result {other:?}"),
        })
    }
}

/// A Check's current result and, when it ran, the commit it ran against and its output tail.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentResult {
    pub result: CheckResult,
    pub commit_sha: Option<String>,
    pub output_tail: Option<String>,
    /// When the run started; `None` when not run.
    pub started_at: Option<String>,
    /// When an accepted judged-on change marked the Check's last run stale (`checks.stale_since`).
    pub stale_since: Option<String>,
}

impl CurrentResult {
    /// Whether this result no longer says anything about the branch: it ran against a commit that is
    /// not the branch head `head`, or it started before an accepted judged-on change marked it stale
    /// (issue #163). A result never run is not stale, and the branch head alone can't make one stale
    /// when it can't be read (the worktree is gone, so the branch can no longer move).
    pub fn is_stale(&self, head: Option<&str>) -> bool {
        if self.result == CheckResult::NotRun {
            return false;
        }
        let marked = matches!((self.started_at.as_deref(), self.stale_since.as_deref()), (Some(ran), Some(since)) if ran < since);
        marked
            || matches!((self.commit_sha.as_deref(), head), (Some(ran), Some(head)) if ran != head)
    }
}

/// Attach (or replace) the Check on `criterion_id`. Human-only. Replacing a Check resets its result
/// to not run.
pub fn set_check(
    conn: &mut Connection,
    actor_id: &str,
    criterion_id: &str,
    command: &str,
    timeout_secs: Option<i64>,
) -> anyhow::Result<Check> {
    let tx = conn.transaction()?;
    let check = set_check_in_tx(&tx, actor_id, criterion_id, command, timeout_secs)?;
    tx.commit()?;
    Ok(check)
}

/// [`set_check`] inside the caller's transaction, human-only all the same.
pub(crate) fn set_check_in_tx(
    tx: &Transaction,
    actor_id: &str,
    criterion_id: &str,
    command: &str,
    timeout_secs: Option<i64>,
) -> anyhow::Result<Check> {
    let command = command.trim();
    anyhow::ensure!(!command.is_empty(), "a Check needs a command");
    let timeout_secs = timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    anyhow::ensure!(timeout_secs > 0, "a Check's timeout must be positive");
    let now = now();
    require(tx, actor_id, Act::Shape, Record::Criterion(criterion_id))?;
    let (story_id, epic_id, project_id): (String, String, String) = tx
        .query_row(
            "SELECT c.story_id, s.epic_id, s.project_id FROM acceptance_criteria c
             JOIN stories s ON s.id = c.story_id WHERE c.id = ?1",
            params![criterion_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .with_context(|| format!("criterion {criterion_id:?} not found"))?;
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM checks WHERE criterion_id = ?1",
            params![criterion_id],
            |r| r.get(0),
        )
        .optional()?;
    let id = match existing {
        Some(id) => {
            tx.execute(
                "UPDATE checks SET command = ?1, timeout_secs = ?2, updated_at = ?3 WHERE id = ?4",
                params![command, timeout_secs, now, id],
            )?;
            id
        }
        None => {
            let id = new_id();
            tx.execute(
                "INSERT INTO checks (id, criterion_id, command, timeout_secs, created_by, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![id, criterion_id, command, timeout_secs, actor_id, now],
            )?;
            id
        }
    };
    record_event(
        tx,
        &project_id,
        "check",
        &id,
        EventScope {
            story_id: Some(&story_id),
            epic_id: Some(&epic_id),
        },
        actor_id,
        "check.set",
        &serde_json::json!({ "command": command, "label": format!("Set the Check to `{command}`") }),
        &now,
    )?;
    Ok(Check {
        id,
        criterion_id: criterion_id.to_string(),
        command: command.to_string(),
        timeout_secs,
    })
}

/// Remove the Check from `criterion_id`; the criterion is then judged at review. Human-only.
pub fn remove_check(
    conn: &mut Connection,
    actor_id: &str,
    criterion_id: &str,
) -> anyhow::Result<()> {
    let now = now();
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let found: Option<(String, String, String, String)> = tx
        .query_row(
            "SELECT k.id, c.story_id, s.epic_id, s.project_id FROM checks k
             JOIN acceptance_criteria c ON c.id = k.criterion_id
             JOIN stories s ON s.id = c.story_id WHERE k.criterion_id = ?1",
            params![criterion_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((check_id, story_id, epic_id, project_id)) = found else {
        return Ok(());
    };
    tx.execute("DELETE FROM checks WHERE id = ?1", params![check_id])?;
    record_event(
        &tx,
        &project_id,
        "check",
        &check_id,
        EventScope {
            story_id: Some(&story_id),
            epic_id: Some(&epic_id),
        },
        actor_id,
        "check.removed",
        &serde_json::json!({ "label": "Removed the Check" }),
        &now,
    )?;
    tx.commit()?;
    Ok(())
}

/// The Check on `criterion_id`, if it has one.
pub fn check_for_criterion(conn: &Connection, criterion_id: &str) -> anyhow::Result<Option<Check>> {
    conn.query_row(
        "SELECT id, criterion_id, command, timeout_secs FROM checks WHERE criterion_id = ?1",
        params![criterion_id],
        row_to_check,
    )
    .optional()
    .context("failed to read the Check")
}

/// One finished run of a Check, as Flywheel records it at hand-off.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRunRecord<'a> {
    pub commit_sha: &'a str,
    pub result: CheckResult,
    pub exit_code: Option<i64>,
    pub output_tail: Option<&'a str>,
    pub started_at: &'a str,
    pub ended_at: &'a str,
}

/// Record a run of record. `NotRun` is not a run and is refused.
pub fn record_check_run(
    conn: &mut Connection,
    check_id: &str,
    run: &CheckRunRecord,
) -> anyhow::Result<String> {
    record_check_run_in_tx(conn, check_id, run)
}

/// [`record_check_run`] on the caller's connection or transaction: the hand-off records every
/// result in the one transaction that moves the Story.
pub(crate) fn record_check_run_in_tx(
    conn: &Connection,
    check_id: &str,
    run: &CheckRunRecord,
) -> anyhow::Result<String> {
    anyhow::ensure!(
        run.result != CheckResult::NotRun,
        "a recorded run has a result"
    );
    let story_id: String = conn
        .query_row(
            "SELECT c.story_id FROM checks k JOIN acceptance_criteria c ON c.id = k.criterion_id WHERE k.id = ?1",
            params![check_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Check {check_id:?} not found"))?;
    let actor_id = run_ledger::recorder(conn)?;
    run_ledger::append_run(
        conn,
        &NewRun {
            subject: Subject::Story(&story_id),
            kind: RunKind::Check,
            actor_id: &actor_id,
            head_sha: Some(run.commit_sha),
            verdict: run.result.as_str(),
            evidence_ref: None,
            started_at: run.started_at,
            ended_at: run.ended_at,
            check: Some(CheckEvidence {
                check_id,
                exit_code: run.exit_code,
                output_tail: run.output_tail,
            }),
        },
    )
}

/// A Check's current result: its latest run that started after the Check's last edit, or not run.
pub fn current_result(conn: &Connection, check_id: &str) -> anyhow::Result<CurrentResult> {
    /// `(result, commit_sha, output_tail, started_at, stale_since)` of the latest run.
    type LatestRun = (String, String, Option<String>, String, Option<String>);
    let latest: Option<LatestRun> = conn
        .query_row(
            "SELECT r.verdict, r.head_sha, r.output_tail, r.started_at, k.stale_since FROM run_ledger r
             JOIN checks k ON k.id = r.check_id
             WHERE r.check_id = ?1 AND r.kind = 'check' AND r.started_at >= k.updated_at
             ORDER BY r.started_at DESC, r.id DESC LIMIT 1",
            params![check_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    Ok(match latest {
        None => CurrentResult {
            result: CheckResult::NotRun,
            commit_sha: None,
            output_tail: None,
            started_at: None,
            stale_since: None,
        },
        Some((result, sha, tail, started_at, stale_since)) => CurrentResult {
            result: CheckResult::parse_stored(&result)?,
            commit_sha: Some(sha),
            output_tail: tail,
            started_at: Some(started_at),
            stale_since,
        },
    })
}

/// Mark the last run of the Check on `criterion_id` stale (issue #163): an accepted Amend criterion
/// that keeps its Check. The run is kept; [`CurrentResult::is_stale`] reads it as stale until a run
/// that starts after now. A criterion with no Check has no run to mark. Returns the Check marked.
pub(crate) fn mark_last_run_stale_in_tx(
    tx: &Transaction,
    actor_id: &str,
    criterion_id: &str,
    proposal_id: &str,
) -> anyhow::Result<Option<String>> {
    let found: Option<(String, String, String, String)> = tx
        .query_row(
            "SELECT k.id, c.story_id, s.epic_id, s.project_id FROM checks k
             JOIN acceptance_criteria c ON c.id = k.criterion_id
             JOIN stories s ON s.id = c.story_id WHERE k.criterion_id = ?1",
            params![criterion_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((check_id, story_id, epic_id, project_id)) = found else {
        return Ok(None);
    };
    let now = now();
    tx.execute(
        "UPDATE checks SET stale_since = ?1 WHERE id = ?2",
        params![now, check_id],
    )?;
    record_event(
        tx,
        &project_id,
        "check",
        &check_id,
        EventScope {
            story_id: Some(&story_id),
            epic_id: Some(&epic_id),
        },
        actor_id,
        "check.marked_stale",
        &serde_json::json!({ "proposal_id": proposal_id, "label": "Marked the Check's last run stale: its criterion changed" }),
        &now,
    )?;
    Ok(Some(check_id))
}

/// Every Check of a Story, in its criteria's order.
pub fn checks_for_story(conn: &Connection, story_id: &str) -> anyhow::Result<Vec<Check>> {
    let mut stmt = conn.prepare(
        "SELECT k.id, k.criterion_id, k.command, k.timeout_secs FROM checks k
         JOIN acceptance_criteria c ON c.id = k.criterion_id
         WHERE c.story_id = ?1 ORDER BY c.rank, c.id",
    )?;
    let rows = stmt
        .query_map(params![story_id], row_to_check)?
        .collect::<Result<Vec<_>, _>>();
    rows.context("failed to read the Story's Checks")
}

/// The commit at the head of a Story's branch, read from its worktree: what a result is compared
/// with to tell whether it is stale. `None` when the Story has no worktree on disk.
pub fn branch_head(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    let Some(worktree) = crate::domain::worktree::worktree_for_story(conn, story_id)? else {
        return Ok(None);
    };
    let worktree_path = std::path::Path::new(&worktree.path);
    if !worktree_path.is_dir() {
        return Ok(None);
    }
    worktree_head(worktree_path).map(Some)
}

/// The commit `HEAD` names in the worktree at `worktree_path`.
pub fn worktree_head(worktree_path: &std::path::Path) -> anyhow::Result<String> {
    let out = crate::git::git_at(worktree_path, &["rev-parse", "HEAD"])?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}
