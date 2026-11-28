//! Merge (docs/mvp-spec.md §2 "In review → Merged", §8, issue #155): the developer merges an In
//! review Story from its review card. Merged means the merge commit is on the local base branch and
//! the worktree is removed. Merge never pushes.
//!
//! [`merge_story`] is human-only, and refuses (writing nothing, in git or on the board) unless:
//! the Story is In review, no session is live, every criterion is accepted, no new ADR is marked Not
//! an ADR or Wrong decision (issue #164), the worktree is clean,
//! and every Check passed at the branch's current head. A failed, timed out, not run or stale Check
//! needs [`MergeOptions::with_failing_checks`], which is recorded on the review and in the
//! `story.merged` event. A merge that would conflict refuses, naming the paths.
//!
//! The commit (ADR 0009): when a checkout has the base branch checked out and clean, `git merge
//! --no-ff` runs there (aborted on failure); checked out but dirty, Merge refuses and says so;
//! otherwise the same two-parent commit is built with plumbing and the branch moved by
//! compare-and-swap. Then the worktree is removed and the branch deleted once it is contained in
//! the base branch, and one board transaction moves the Story to Merged, closes its review and links
//! each ADR the branch adds to the Story by path (issue #161). An ADR accepted in shaping keeps its
//! Epic Proposal and gets no second link, and an ADR some record already links is left as it is.
//!
//! Once the commit is on the base branch the Story is Merged, whatever happens next: a worktree or
//! branch that could not be removed is reported in [`MergeOutcome::cleanup_warning`] and left for
//! the fleet's reclaim, never a reason to leave the Story In review (a retry would merge twice).

use std::fmt;
use std::path::Path;

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::domain::adr_link::{is_linked, link_adr_in_tx, AdrLinkTarget};
use crate::domain::authority::{require, Act, Record};
use crate::domain::landing;
use crate::domain::readiness::{readiness, Readiness, ReadinessInput};
use crate::domain::review::{
    close_review_in_tx, open_review_in_tx, read_review_diff, review_for_story, ReviewDiff,
};
use crate::domain::review_decisions::{accepted_epic_adrs, new_adr_paths};
use crate::domain::story::{get_story, set_story_state_in_tx, Story, StoryState};
use crate::domain::worktree::{record_worktree_removed_in_tx, worktree_for_story, Worktree};
use crate::domain::{now, record_event, EventScope};
use crate::forge::ForgeCli;
use crate::git::{self, MergePrecheck};

/// The developer's choices at Merge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeOptions {
    /// "Merge with failing Check": merge although a Check failed, timed out, did not run or is
    /// stale. Recorded with the Checks it overrode.
    pub with_failing_checks: bool,
}

/// How the merge commit was written (ADR 0009).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    /// `git merge --no-ff` in the clean checkout that has the base branch checked out.
    Checkout,
    /// `merge-tree`, `commit-tree` and a compare-and-swap `update-ref`: no checkout has the base
    /// branch.
    Plumbing,
    /// The forge merged the Story's request (ADR 0042); the commit is on the remote base branch.
    PullRequest,
    /// The project's landing command landed the branch (ADR 0042).
    Command,
}

impl MergeMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            MergeMethod::Checkout => "checkout",
            MergeMethod::Plumbing => "plumbing",
            MergeMethod::PullRequest => "pull_request",
            MergeMethod::Command => "command",
        }
    }

    /// The commit was not written by Flywheel in a local checkout: the branch's own commits need
    /// not be on the local base branch.
    pub fn is_request(self) -> bool {
        matches!(self, MergeMethod::PullRequest | MergeMethod::Command)
    }
}

/// What a Merge did.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeOutcome {
    pub project_id: String,
    pub merge_commit: String,
    pub base_branch: String,
    pub method: MergeMethod,
    /// The Checks "Merge with failing Check" overrode; empty when none needed it.
    pub failing_checks_overridden: Vec<Value>,
    /// The worktree or branch the Merge could not remove after the commit landed.
    pub cleanup_warning: Option<String>,
    /// The new ADRs Merge linked to the Story, by path.
    pub adrs_linked: Vec<String>,
    /// `Some` when the Story is Landing, not Merged: the request Merge opened, or the landing
    /// command's own run (ADR 0042).
    pub landing: Option<LandingStarted>,
}

/// What Merge started instead of a local merge.
#[derive(Debug, Clone, PartialEq)]
pub struct LandingStarted {
    pub mode: String,
    pub request_url: Option<String>,
    /// A step that did not stop the landing but the developer should read, for example auto-merge
    /// that could not be turned on.
    pub note: Option<String>,
}

/// A Merge refused before anything was written, with a reason meant for the developer. Its text
/// never carries a filesystem path or git's own output, so the command may show it as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRefused(pub String);

impl fmt::Display for MergeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MergeRefused {}

pub(crate) fn refuse<T>(reason: impl Into<String>) -> anyhow::Result<T> {
    Err(MergeRefused(reason.into()).into())
}

/// The ADRs the branch adds between `base_tip` and `head`, relative to the project, as ADR links
/// are, also for a project in a subdirectory of its repository. One accepted in shaping keeps its
/// Epic Proposal and is left out.
pub(crate) fn new_adrs_of(
    conn: &Connection,
    story: &Story,
    repo: &Path,
    base_tip: &str,
    head: &str,
) -> anyhow::Result<Vec<String>> {
    let shaped: Vec<String> = accepted_epic_adrs(conn, &story.epic_id)?
        .into_iter()
        .map(|(_, d)| d.path)
        .collect();
    Ok(
        new_adr_paths(&git::project_review_files(repo, base_tip, head)?)
            .into_iter()
            .filter(|p| !shaped.contains(p))
            .collect(),
    )
}

/// Merge `story_id` into its base branch. See the module documentation for every refusal and for
/// how the commit is written.
pub fn merge_story(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    options: MergeOptions,
) -> anyhow::Result<MergeOutcome> {
    merge_story_with(conn, actor_id, story_id, options, &ForgeCli::from_env())
}

/// [`merge_story`] with the forge CLIs looked up on `cli`'s search path: a test gives it a directory
/// of stub `gh` binaries.
pub fn merge_story_with(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    options: MergeOptions,
    cli: &ForgeCli,
) -> anyhow::Result<MergeOutcome> {
    require(conn, actor_id, Act::Merge, Record::Story(story_id))?;
    let story =
        get_story(conn, story_id)?.with_context(|| format!("Story {story_id:?} not found"))?;
    let worktree = worktree_for_story(conn, story_id)?;
    let repo_path: String = conn.query_row(
        "SELECT repo_path FROM projects WHERE id = ?1",
        params![story.project_id],
        |r| r.get(0),
    )?;
    let repo = Path::new(&repo_path);
    let ready = readiness(
        ReadinessInput {
            story: &story,
            worktree: worktree.as_ref(),
            worktree_on_disk: worktree
                .as_ref()
                .is_some_and(|w| Path::new(&w.path).is_dir()),
            repo,
            with_failing_checks: options.with_failing_checks,
            issue_awaited: crate::domain::issue_mirror_refs::issue_awaited(conn, story_id)?,
        },
        || review_for_story(conn, story_id),
    )?;
    let review = match ready {
        Readiness::Refused(reason) => return refuse(reason),
        Readiness::Ready(review) => *review,
    };
    let Some(worktree) = worktree else {
        anyhow::bail!("{} is ready and has no worktree", story.key);
    };
    let worktree_path = Path::new(&worktree.path);
    let head = review
        .head_sha
        .clone()
        .context("could not read the Story branch's head")?;
    let base = worktree.base_branch.clone();
    let base_tip = git::rev_parse_commit(repo, &format!("refs/heads/{base}"))
        .with_context(|| format!("could not read the base branch {base:?}"))?;
    if git::git_output_at(repo, &["merge-base", "--is-ancestor", &head, &base_tip])?
        .status
        .success()
    {
        return refuse(format!(
            "{}'s branch has nothing that is not already on {base}: there is nothing to merge.",
            story.key
        ));
    }
    // The project's landing mode (ADR 0042): a request or a landing command replaces everything from
    // here to the commit; only a project with no forge to land on keeps the local merge.
    let settings = landing::read_settings(conn, &story.project_id)?;
    let remote_url = git::remote_url(repo, "origin")?;
    let route = landing::route_for(&settings, remote_url.as_deref())?;
    if route != landing::Route::Local {
        let overridden: Vec<Value> = review
            .failing_checks
            .iter()
            .map(|k| k.override_record())
            .collect();
        let diff = if review.review.is_none() {
            Some(read_review_diff(worktree_path, &base, &head)?)
        } else {
            None
        };
        return landing::start_landing(
            conn,
            actor_id,
            landing::LandingInput {
                story: &story,
                worktree: &worktree,
                repo,
                head: &head,
                base: &base,
                overridden,
                diff,
                remote_url: remote_url.as_deref(),
            },
            &settings,
            route,
            cli,
        );
    }
    if let MergePrecheck::Conflicts(paths) = git::merge_tree_check(repo, &base_tip, &head)? {
        return refuse(format!(
            "Merging {} into {base} would conflict in {}. Rebase needed: request changes so the agent rebases.",
            story.key,
            paths.join(", ")
        ));
    }
    let checkout = git::checkout_of_branch(repo, &base)?;
    if let Some(checkout) = &checkout {
        let changed = git::tracked_changes(checkout)?;
        if !changed.is_empty() {
            return refuse(format!(
                "{base} is checked out with uncommitted changes ({}). Commit or stash them, then merge.",
                changed.join(", ")
            ));
        }
    }
    let overridden: Vec<Value> = review
        .failing_checks
        .iter()
        .map(|k| k.override_record())
        .collect();
    // A Story handed off before reviews existed has no open review: open it now, so the decision has
    // a row to land on.
    let diff = if review.review.is_none() {
        Some(read_review_diff(worktree_path, &base, &head)?)
    } else {
        None
    };
    // The ADRs the branch adds, read now: the worktree is gone after the git step.
    let new_adrs = new_adrs_of(conn, &story, repo, &base_tip, &head)?;

    // The git step. Everything above wrote nothing.
    let message = format!(
        "Merge {}: {}\n\nMerged in Flywheel from {}.",
        story.key, story.title, worktree.branch
    );
    let (merge_commit, method) = match &checkout {
        Some(checkout) => {
            git::merge_no_ff(checkout, &worktree.branch, &message)?;
            (
                git::rev_parse_commit(checkout, "HEAD")?,
                MergeMethod::Checkout,
            )
        }
        None => (
            git::merge_without_checkout(repo, &base, &head, &message)?,
            MergeMethod::Plumbing,
        ),
    };

    finish_merge(
        conn,
        actor_id,
        MergeDone {
            story: &story,
            worktree: &worktree,
            repo,
            head: &head,
            base: &base,
            merge_commit,
            method,
            overridden,
            diff,
            new_adrs,
        },
    )
}

/// Everything the board step of a merge needs, however the commit reached the base branch.
pub(crate) struct MergeDone<'a> {
    pub story: &'a Story,
    pub worktree: &'a Worktree,
    pub repo: &'a Path,
    pub head: &'a str,
    pub base: &'a str,
    pub merge_commit: String,
    pub method: MergeMethod,
    pub overridden: Vec<Value>,
    pub diff: Option<ReviewDiff>,
    pub new_adrs: Vec<String>,
}

/// The step after the commit is on the base branch (or the forge says the request merged): remove
/// the worktree and the branch, then one board transaction moves the Story to Merged, closes its
/// review and links the new ADRs. `actor_id` is the developer for a local merge and the system
/// actor for a request that merged on the forge.
pub(crate) fn finish_merge(
    conn: &mut Connection,
    actor_id: &str,
    done: MergeDone<'_>,
) -> anyhow::Result<MergeOutcome> {
    let MergeDone {
        story,
        worktree,
        repo,
        head,
        base,
        merge_commit,
        method,
        overridden,
        diff,
        new_adrs,
    } = done;
    let story_id = story.id.as_str();
    let worktree_path = Path::new(&worktree.path);
    let base = base.to_string();
    // The commit is on the base branch: the Story is Merged from here on.
    let mut warnings = Vec::new();
    let removed = match git::worktree_remove(repo, worktree_path) {
        Ok(_) => true,
        Err(e) => {
            eprintln!("merge of {}: worktree removal failed: {e:#}", story.key);
            warnings.push("its worktree could not be removed");
            false
        }
    };
    if removed {
        let deleted = if method.is_request() {
            // A squash or rebase merge leaves the branch's commits off the base branch: the forge said it
            // merged, so the branch goes by compare-and-swap on its tip alone (ADR 0042).
            git::delete_branch_at(repo, &worktree.branch, head)
        } else {
            git::delete_merged_branch(repo, &worktree.branch, head, &merge_commit)
        };
        if let Err(e) = deleted {
            eprintln!("merge of {}: branch deletion failed: {e:#}", story.key);
            warnings.push("its branch could not be deleted");
        }
    }
    let cleanup_warning = (!warnings.is_empty()).then(|| {
        format!(
            "{} is merged, but {}. Reclaim it from the worktree inventory.",
            story.key,
            warnings.join(" and ")
        )
    });

    let now = now();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(diff) = &diff {
        open_review_in_tx(
            &tx,
            &story.project_id,
            story_id,
            None,
            diff,
            &Value::Array(Vec::new()),
            &Value::Array(Vec::new()),
        )?;
    }
    if removed {
        record_worktree_removed_in_tx(&tx, worktree, story_id, &story.key, actor_id, &now)?;
    }
    set_story_state_in_tx(&tx, actor_id, story_id, StoryState::Merged)?;
    let request_url: Option<String> = tx
        .query_row(
            "SELECT request_url FROM landings WHERE id = (SELECT landing_id FROM landing_stories WHERE story_id = ?1)",
            params![story_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    tx.execute(
        "UPDATE landings SET request_state = 'merged', note = NULL, updated_at = ?1 WHERE id = (SELECT landing_id FROM landing_stories WHERE story_id = ?2)",
        params![now, story_id],
    )?;
    let overridden_json = Value::Array(overridden.clone());
    close_review_in_tx(
        &tx,
        story_id,
        actor_id,
        "merged",
        (!overridden.is_empty()).then_some(&overridden_json),
        None,
    )?;
    let mut adrs_linked = Vec::new();
    for path in new_adrs {
        if !is_linked(&tx, &story.project_id, &path)? {
            link_adr_in_tx(
                &tx,
                actor_id,
                &story.project_id,
                &path,
                &AdrLinkTarget::Story(story_id.to_string()),
                &now,
            )?;
            adrs_linked.push(path);
        }
    }
    let label = if overridden.is_empty() {
        format!("Merged {} into {base}", story.key)
    } else {
        format!(
            "Merged {} into {base} with {} failing Check(s)",
            story.key,
            overridden.len()
        )
    };
    record_event(
        &tx,
        &story.project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&story.epic_id),
        },
        actor_id,
        "story.merged",
        &serde_json::json!({
            "merge_commit": merge_commit,
            "base_branch": base,
            "branch": worktree.branch,
            "method": method.as_str(),
            "failing_checks_overridden": overridden_json,
            "cleanup_warning": cleanup_warning,
            "adrs_linked": adrs_linked,
            "request_url": request_url,
            "label": label,
        }),
        &now,
    )?;
    tx.commit()
        .context("the merge commit is on the base branch, but the board could not record it")?;

    Ok(MergeOutcome {
        project_id: story.project_id.clone(),
        merge_commit,
        base_branch: base,
        method,
        failing_checks_overridden: overridden,
        cleanup_warning,
        adrs_linked,
        landing: None,
    })
}
