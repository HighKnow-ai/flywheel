//! Readiness: may this Story land? One answer for the Developer's Merge and, later, for the Batcher
//! (ADR draft 3). It writes nothing and merges nothing.

use std::path::Path;

use crate::domain::review::StoryReview;
use crate::domain::review_decisions::stored_adr_decisions;
use crate::domain::story::{Story, StoryState};
use crate::domain::worktree::Worktree;
use crate::git;

/// The facts of the Story and its worktree that readiness judges.
pub struct ReadinessInput<'a> {
    pub story: &'a Story,
    pub worktree: Option<&'a Worktree>,
    pub worktree_on_disk: bool,
    pub repo: &'a Path,
    /// "Merge with failing Check": a Check that failed, timed out, did not run or is stale does not
    /// refuse.
    pub with_failing_checks: bool,
    /// The project mirrors and the Story's issue is not made yet (`issue_mirror_refs::issue_awaited`).
    pub issue_awaited: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Readiness {
    /// The Story may land. Carries the review read to decide it.
    Ready(Box<StoryReview>),
    /// A reason meant for the developer; it never carries a filesystem path or git's own output.
    Refused(String),
}

/// Judge `input`. `load_review` reads the Story's review and runs only once the worktree is known
/// to be an owned one on disk, so a refusal of the worktree never waits on the review's git reads.
pub fn readiness(
    input: ReadinessInput<'_>,
    load_review: impl FnOnce() -> anyhow::Result<StoryReview>,
) -> anyhow::Result<Readiness> {
    let story = input.story;
    if story.state != StoryState::InReview.as_str() {
        return Ok(refused(format!(
            "Only a Story In review merges, and {} is {}.",
            story.key,
            story.state.replace('_', " ")
        )));
    }
    if input.issue_awaited {
        return Ok(refused(format!(
            "{}'s issue is still in the outbox. It lands once the issue exists, so the pull request can cite it.",
            story.key
        )));
    }
    let Some(worktree) = input.worktree else {
        return Ok(refused(format!(
            "{} has no worktree to merge from.",
            story.key
        )));
    };
    if !input.worktree_on_disk {
        return Ok(refused(format!(
            "{}'s worktree is missing from disk. Recreate it, or drop the Story.",
            story.key
        )));
    }
    if let Some(reason) = unowned(worktree, input.repo) {
        return Ok(refused(reason));
    }
    let review = load_review()?;
    Ok(
        match review_refusal(&story.key, &review, input.with_failing_checks) {
            Some(reason) => refused(reason),
            None => Readiness::Ready(Box::new(review)),
        },
    )
}

fn refused(reason: impl Into<String>) -> Readiness {
    Readiness::Refused(reason.into())
}

/// A worktree or branch Flywheel does not own, as Drop refuses it.
fn unowned(worktree: &Worktree, repo: &Path) -> Option<String> {
    let path = Path::new(&worktree.path);
    if path == repo || !path.starts_with(git::worktree_root_from_env()) {
        return Some("Merge refused: the Story's worktree is not a Flywheel worktree.".into());
    }
    let branch = worktree.branch.as_str();
    if branch == worktree.base_branch
        || !branch.starts_with(crate::branch::FLYWHEEL_BRANCH_NAMESPACE)
    {
        return Some("Merge refused: the Story's branch is not a Flywheel Story branch.".into());
    }
    None
}

/// The refusals that read the board and the worktree, in the order the developer fixes them.
fn review_refusal(key: &str, review: &StoryReview, with_failing_checks: bool) -> Option<String> {
    if review.live_session {
        return Some(format!("{key} has a live session. Stop it before merging."));
    }
    let unaccepted: Vec<String> = review
        .unaccepted()
        .map(|c| format!("\"{}\"", c.statement))
        .collect();
    if !unaccepted.is_empty() {
        return Some(format!(
            "Accept every criterion before merging. Not accepted yet: {}.",
            unaccepted.join(", ")
        ));
    }
    let held: Vec<String> = review
        .review
        .as_ref()
        .map(|r| stored_adr_decisions(&r.adr_decisions))
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.decision.holds_merge())
        .map(|d| format!("{} ({})", d.path, d.decision.words()))
        .collect();
    if !held.is_empty() {
        return Some(format!(
            "An ADR is marked for the agent to change: {}. Request changes to send it back, or set it to Keep.",
            held.join(", ")
        ));
    }
    if !review.uncommitted.is_empty() {
        return Some(format!(
            "{key}'s worktree has uncommitted changes ({}). Commit or discard them, then merge.",
            review.uncommitted.join(", ")
        ));
    }
    if !review.failing_checks.is_empty() && !with_failing_checks {
        let named: Vec<String> = review
            .failing_checks
            .iter()
            .map(|k| format!("`{}` ({})", k.command, k.failing_words()))
            .collect();
        return Some(format!(
            "A Check has not passed at the branch's head: {}. Re-run the Checks, or use Merge with failing Check.",
            named.join(", ")
        ));
    }
    None
}
