//! Needs you (docs/mvp-spec.md §2 "Needs you", issue #156): the ranked list of everything waiting on
//! the developer in one project, built by `query::needs_you::needs_you` from literal SQL and the
//! existing derivations.
//!
//! The order is the spec's: Gated actions, permission requests and agent questions mixed by age; then
//! Stopped Stories (a missing worktree is one of them, with Recreate); then Stories In review; then
//! Confirm exit test; then Shaping Rounds waiting. Within a kind, oldest first, and the item id breaks a
//! tie, so two reads of an unchanged database agree. A stop the developer made stays out.
//!
//! Records are made through the domain writers; sessions, requests, worktrees and Rounds are written
//! as rows with fixed timestamps, so the ages the ranking reads are the test's own.

mod common;

use flywheel_core::domain::run_ledger::append_correction;
use flywheel_core::domain::{epic, milestone, story};
use flywheel_core::ids::new_id;
use flywheel_core::query::needs_you::{needs_you, NeedsYouItem, NeedsYouKind};
use flywheel_core::query::needs_you_kinds::{Payload, EPIC_PROPOSAL_RANK, KINDS};
use rusqlite::{params, Connection};

struct Board {
    conn: Connection,
    actor_id: String,
    project_id: String,
    milestone_id: String,
    epic_id: String,
}

fn board() -> Board {
    let (mut conn, actor_id, project) = common::seeded_project();
    let m = milestone::create_milestone(
        &mut conn,
        &project.id,
        &actor_id,
        "Board and review",
        Some("A Story merges in Flywheel alone"),
    )
    .expect("create_milestone");
    let e = epic::create_epic(&mut conn, &actor_id, &m.id, "Roster and Needs you")
        .expect("create_epic");
    Board {
        conn,
        actor_id,
        project_id: project.id,
        milestone_id: m.id,
        epic_id: e.id,
    }
}

impl Board {
    fn epic(&mut self, title: &str) -> String {
        epic::create_epic(&mut self.conn, &self.actor_id, &self.milestone_id, title)
            .expect("create_epic")
            .id
    }

    /// A Story of `epic_id` in `state`, last touched at `at`.
    fn story_in(&mut self, epic_id: &str, title: &str, state: &str, at: &str) -> (String, String) {
        let s = story::create_story(&mut self.conn, &self.actor_id, epic_id, title)
            .expect("create_story");
        self.conn
            .execute(
                "UPDATE stories SET state = ?1, updated_at = ?2 WHERE id = ?3",
                params![state, at, s.id],
            )
            .unwrap();
        (s.id, s.key)
    }

    fn story(&mut self, title: &str, state: &str, at: &str) -> (String, String) {
        let epic_id = self.epic_id.clone();
        self.story_in(&epic_id, title, state, at)
    }

    /// A Story session. `ended` with its ending reason, or live (`running`) when `None`.
    fn session(&mut self, story_id: &str, started_at: &str, ended: Option<(&str, &str)>) -> String {
        let id = new_id();
        let (status, ended_at, reason) = match ended {
            Some((at, reason)) => ("interrupted", Some(at), Some(reason)),
            None => ("running", None, None),
        };
        self.conn
            .execute(
                "INSERT INTO sessions (id, kind, story_id, project_id, actor_id, status, permission_mode, log_path, \
                 started_at, ended_at, ending_reason) VALUES (?1, 'story', ?2, ?3, ?4, ?5, 'acceptEdits', '/log', ?6, ?7, ?8)",
                params![id, story_id, self.project_id, self.actor_id, status, started_at, ended_at, reason],
            )
            .unwrap();
        id
    }

    /// A pending request on `session_id`, raised at `at`.
    fn request(
        &mut self,
        session_id: &str,
        story_id: &str,
        tool: &str,
        payload: &str,
        category: Option<&str>,
        at: &str,
    ) -> String {
        let id = new_id();
        self.conn
            .execute(
                "INSERT INTO permission_requests (id, session_id, story_id, project_id, tool_name, input_payload, status, \
                 destructive_category, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?9)",
                params![id, session_id, story_id, self.project_id, tool, payload, category, self.actor_id, at],
            )
            .unwrap();
        id
    }

    fn worktree(&mut self, story_id: &str, status: &str, at: &str) {
        self.conn
            .execute(
                "INSERT INTO worktrees (id, story_id, project_id, path, branch, base_branch, status, created_by, created_at) \
                 VALUES (?1, ?2, ?3, '/wt', 'story/x', 'main', ?4, ?5, ?6)",
                params![new_id(), story_id, self.project_id, status, self.actor_id, at],
            )
            .unwrap();
    }

    /// A shaping session on an Epic, a Milestone or the Roadmap (both `None`).
    fn shaping_session(
        &mut self,
        epic_id: Option<&str>,
        milestone_id: Option<&str>,
        live: bool,
    ) -> String {
        let id = new_id();
        let (status, ended_at) = if live {
            ("blocked", None)
        } else {
            ("interrupted", Some("2026-10-20T00:00:00Z"))
        };
        self.conn
            .execute(
                "INSERT INTO sessions (id, kind, epic_id, milestone_id, project_id, actor_id, status, permission_mode, \
                 log_path, started_at, ended_at) VALUES (?1, 'shaping', ?2, ?3, ?4, ?5, ?6, 'plan', '/log', \
                 '2026-10-19T00:00:00Z', ?7)",
                params![id, epic_id, milestone_id, self.project_id, self.actor_id, status, ended_at],
            )
            .unwrap();
        id
    }

    /// An open Round on the Epic's Challenge Stage (or a roadmap Round with `epic_id` `None`), posted at
    /// `at`, held by `session_id` when `held`.
    fn open_round(
        &mut self,
        epic_id: Option<&str>,
        session_id: Option<&str>,
        held: bool,
        at: &str,
    ) -> String {
        let stage_id = epic_id.map(|epic_id| {
            let stage_id = new_id();
            self.conn
                .execute(
                    "INSERT INTO stages (id, project_id, epic_id, kind, state, rank, opened_at) \
                     VALUES (?1, ?2, ?3, 'challenge_spec', 'open', 1, ?4)",
                    params![stage_id, self.project_id, epic_id, at],
                )
                .unwrap();
            stage_id
        });
        let id = new_id();
        let held_request_id = held.then(new_id);
        let trigger = if stage_id.is_none() {
            Some("revisit")
        } else {
            None
        };
        self.conn
            .execute(
                "INSERT INTO rounds (id, project_id, stage_id, session_id, number, note, state, held_request_id, posted_at, \
                 trigger_type) VALUES (?1, ?2, ?3, ?4, 1, 'note', 'open', ?5, ?6, ?7)",
                params![id, self.project_id, stage_id, session_id, held_request_id, at, trigger],
            )
            .unwrap();
        id
    }

    /// A Proposal filed by `session_id` on `epic_id` at `at`, in `state`; in a shaping Stage when `stage_id`.
    #[allow(clippy::too_many_arguments)]
    fn proposal(
        &mut self,
        session_id: &str,
        epic_id: Option<&str>,
        verb: &str,
        target: &str,
        state: &str,
        stage_id: Option<&str>,
        at: &str,
    ) -> String {
        let id = new_id();
        let decided_by =
            (state == "accepted" || state == "rejected").then(|| self.actor_id.clone());
        let withdrawn_at = (state == "withdrawn").then_some(at);
        self.conn
            .execute(
                "INSERT INTO proposals (id, project_id, session_id, epic_id, verb, target_type, payload, state, decided_by, \
                 created_by, created_at, stage_id, withdrawn_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '{}', ?7, ?8, ?9, ?10, ?11, ?12)",
                params![id, self.project_id, session_id, epic_id, verb, target, state, decided_by, self.actor_id, at, stage_id, withdrawn_at],
            )
            .unwrap();
        id
    }

    fn list(&self) -> Vec<NeedsYouItem> {
        needs_you(&self.conn, &self.project_id).expect("needs_you")
    }
}

/// Spec §5 "One row" (issue #162): the pending Proposals Story sessions filed are ONE item, "n from m
/// Stories", ranked after Confirm exit test and before the Shaping Rounds, waiting since the oldest. A
/// judged-on change (an amended criterion or Epic spec, issue #163) is not counted, nor a withdrawn or
/// decided Proposal, nor one a shaping session filed.
#[test]
fn proposals_from_execution_are_one_row_n_from_m_stories() {
    let mut b = board();
    let epic_id = b.epic_id.clone();
    let other_epic = b.epic("Other");
    let (a, _) = b.story("Files two", "running", "2026-10-01T00:00:00Z");
    let (c, _) = b.story_in(&other_epic, "Files one", "running", "2026-10-01T00:00:00Z");
    let sa = b.session(&a, "2026-10-01T00:00:00Z", None);
    let sa_old = b.session(
        &a,
        "2026-09-30T00:00:00Z",
        Some(("2026-09-30T01:00:00Z", "stopped_by_developer")),
    );
    let sc = b.session(&c, "2026-10-01T00:00:00Z", None);
    b.proposal(
        &sa,
        Some(&epic_id),
        "create",
        "story",
        "pending",
        None,
        "2026-10-02T00:00:00Z",
    );
    b.proposal(
        &sa_old,
        Some(&epic_id),
        "reorder",
        "story",
        "pending",
        None,
        "2026-10-01T05:00:00Z",
    );
    b.proposal(
        &sc,
        None,
        "create",
        "epic",
        "pending",
        None,
        "2026-10-03T00:00:00Z",
    );
    // Not counted: judged-on, withdrawn, decided.
    b.proposal(
        &sa,
        Some(&epic_id),
        "amend",
        "criterion",
        "pending",
        None,
        "2026-09-01T00:00:00Z",
    );
    b.proposal(
        &sc,
        Some(&other_epic),
        "amend",
        "epic",
        "pending",
        None,
        "2026-09-01T00:00:00Z",
    );
    b.proposal(
        &sa,
        Some(&epic_id),
        "create",
        "story",
        "withdrawn",
        None,
        "2026-09-01T00:00:00Z",
    );
    b.proposal(
        &sc,
        Some(&other_epic),
        "create",
        "story",
        "accepted",
        None,
        "2026-09-01T00:00:00Z",
    );
    // A shaping session's Proposal waits in its Stage, not here.
    let shaping = b.shaping_session(Some(&epic_id), None, true);
    let round = b.open_round(Some(&epic_id), Some(&shaping), true, "2026-09-01T00:00:00Z");
    let stage: String = b
        .conn
        .query_row(
            "SELECT stage_id FROM rounds WHERE id = ?1",
            params![round],
            |r| r.get(0),
        )
        .unwrap();
    b.proposal(
        &shaping,
        Some(&epic_id),
        "create",
        "story",
        "pending",
        Some(&stage),
        "2026-09-01T00:00:00Z",
    );

    let items = b.list();
    let rows: Vec<&NeedsYouItem> = items
        .iter()
        .filter(|i| i.kind == NeedsYouKind::Proposals)
        .collect();
    assert_eq!(rows.len(), 1, "one row, whatever the count: {items:?}");
    let row = rows[0];
    let proposals = row.proposals.as_ref().expect("the row carries its counts");
    assert_eq!(
        (proposals.count, proposals.stories),
        (3, 2),
        "3 from 2 Stories"
    );
    assert_eq!(
        (proposals.epics, proposals.roadmap),
        (1, true),
        "they land on one Epic and on the Roadmap"
    );
    assert_eq!(
        row.since, "2026-10-01T05:00:00Z",
        "it has waited since the oldest"
    );
    assert_eq!(row.record.kind, "project");
    assert_eq!(row.record.id.as_deref(), Some(b.project_id.as_str()));
    assert_eq!(NeedsYouKind::Proposals.rank(), 9);
    assert_eq!(NeedsYouKind::Proposals.as_str(), "proposals");
    let ranks: Vec<u8> = items.iter().map(|item| item.kind.rank()).collect();
    assert!(
        ranks.windows(2).all(|w| w[0] <= w[1]),
        "ranks never go down: {ranks:?}"
    );
    let at = items
        .iter()
        .position(|i| i.kind == NeedsYouKind::Proposals)
        .unwrap();
    assert_eq!(
        items[at + 1].kind,
        NeedsYouKind::ShapingRound,
        "decisions about future work: Proposals, then the Round"
    );
}

/// No pending Proposal from execution, no row: a judged-on change alone does not make one.
#[test]
fn no_proposals_row_without_a_pending_proposal_from_execution() {
    let mut b = board();
    let epic_id = b.epic_id.clone();
    let (a, _) = b.story("Files", "running", "2026-10-01T00:00:00Z");
    let sa = b.session(&a, "2026-10-01T00:00:00Z", None);
    b.proposal(
        &sa,
        Some(&epic_id),
        "amend",
        "criterion",
        "pending",
        None,
        "2026-10-02T00:00:00Z",
    );
    b.proposal(
        &sa,
        Some(&epic_id),
        "create",
        "story",
        "rejected",
        None,
        "2026-10-02T00:00:00Z",
    );
    let items = b.list();
    assert!(
        items.iter().all(|i| i.kind != NeedsYouKind::Proposals),
        "{items:?}"
    );
}

fn kinds(items: &[NeedsYouItem]) -> Vec<NeedsYouKind> {
    items.iter().map(|item| item.kind).collect()
}

#[test]
fn an_empty_project_needs_nothing() {
    let b = board();
    assert!(b.list().is_empty());
}

/// Spec §2: live sessions held up first, then finished or dead work, then decisions about future work,
/// whatever order the records were written in.
#[test]
fn the_kinds_rank_in_spec_order_whatever_their_ages() {
    let mut b = board();
    // Oldest first: the Round, then the Epic to confirm, the review, the Stopped Story, the request.
    let round_epic = b.epic("Rounds");
    b.open_round(Some(&round_epic), None, false, "2026-10-01T00:00:00Z");

    let done_epic = b.epic("Shipped already");
    b.conn
        .execute(
            "UPDATE epics SET state = 'ready' WHERE id = ?1",
            params![done_epic],
        )
        .unwrap();
    b.story_in(&done_epic, "Merged one", "merged", "2026-10-02T00:00:00Z");

    let (review, _) = b.story("Handed off", "in_review", "2026-10-03T00:00:00Z");
    b.session(
        &review,
        "2026-10-03T00:00:00Z",
        Some(("2026-10-03T01:00:00Z", "handed_off")),
    );

    let (stopped, _) = b.story("Crashed", "running", "2026-10-04T00:00:00Z");
    b.session(
        &stopped,
        "2026-10-04T00:00:00Z",
        Some(("2026-10-04T01:00:00Z", "crash")),
    );

    let (waiting, _) = b.story("Asks", "running", "2026-10-05T00:00:00Z");
    let live = b.session(&waiting, "2026-10-05T00:00:00Z", None);
    b.request(
        &live,
        &waiting,
        "Bash",
        r#"{"command":"git push origin main"}"#,
        Some("default-branch-push"),
        "2026-10-05T01:00:00Z",
    );

    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![
            NeedsYouKind::GatedAction,
            NeedsYouKind::Stopped,
            NeedsYouKind::Review,
            NeedsYouKind::ConfirmExitTest,
            NeedsYouKind::ShapingRound,
        ]
    );
    let ranks: Vec<u8> = items.iter().map(|item| item.kind.rank()).collect();
    assert!(
        ranks.windows(2).all(|w| w[0] <= w[1]),
        "ranks never go down: {ranks:?}"
    );
}

/// Gated actions, permission requests and questions are one rank, mixed by age; each request is its own
/// item, and the item carries what its card needs.
#[test]
fn requests_and_questions_mix_by_age_oldest_first() {
    let mut b = board();
    let (a, a_key) = b.story("First", "running", "2026-10-01T00:00:00Z");
    let (c, _) = b.story("Second", "running", "2026-10-01T00:00:00Z");
    let sa = b.session(&a, "2026-10-01T00:00:00Z", None);
    let sc = b.session(&c, "2026-10-01T00:00:00Z", None);
    let question = b.request(
        &sc,
        &c,
        "AskUserQuestion",
        r#"{"questions":[{"question":"Which?"}]}"#,
        None,
        "2026-10-01T03:00:00Z",
    );
    let gated = b.request(
        &sa,
        &a,
        "Bash",
        r#"{"command":"git push --force"}"#,
        Some("force-push"),
        "2026-10-01T02:00:00Z",
    );
    let permission = b.request(
        &sa,
        &a,
        "Bash",
        r#"{"command":"npm test"}"#,
        None,
        "2026-10-01T01:00:00Z",
    );

    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![
            NeedsYouKind::PermissionRequest,
            NeedsYouKind::GatedAction,
            NeedsYouKind::Question
        ]
    );
    let ids: Vec<&str> = items
        .iter()
        .map(|i| i.request.as_ref().unwrap().request_id.as_str())
        .collect();
    assert_eq!(
        ids,
        vec![permission.as_str(), gated.as_str(), question.as_str()]
    );

    let first = &items[0];
    assert_eq!(first.record.id.as_deref(), Some(a.as_str()));
    assert_eq!(first.record.key.as_deref(), Some(a_key.as_str()));
    assert_eq!(first.record.title, "First");
    assert_eq!(first.session_id.as_deref(), Some(sa.as_str()));
    assert_eq!(first.since, "2026-10-01T01:00:00Z");
    let gated_item = &items[1];
    assert_eq!(
        gated_item
            .request
            .as_ref()
            .unwrap()
            .destructive_category
            .as_deref(),
        Some("force-push")
    );
    assert_eq!(
        gated_item
            .request
            .as_ref()
            .unwrap()
            .input_payload
            .as_deref(),
        Some(r#"{"command":"git push --force"}"#)
    );
}

/// A request on a session that has ended waits on no one, and an answered one is gone.
#[test]
fn only_pending_requests_on_live_sessions_count() {
    let mut b = board();
    let (s, _) = b.story("Ended", "running", "2026-10-01T00:00:00Z");
    let dead = b.session(
        &s,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-01T02:00:00Z", "stopped_by_developer")),
    );
    b.request(
        &dead,
        &s,
        "Bash",
        r#"{"command":"ls"}"#,
        None,
        "2026-10-01T01:00:00Z",
    );
    let (t, _) = b.story("Answered", "running", "2026-10-01T00:00:00Z");
    let live = b.session(&t, "2026-10-01T00:00:00Z", None);
    let answered = b.request(
        &live,
        &t,
        "Bash",
        r#"{"command":"ls"}"#,
        None,
        "2026-10-01T01:00:00Z",
    );
    b.conn
        .execute(
            "UPDATE permission_requests SET status = 'allowed' WHERE id = ?1",
            params![answered],
        )
        .unwrap();
    assert!(b.list().is_empty(), "{:?}", b.list());
}

/// Spec §2 "Attention": a stop the developer made still reads Stopped, but stays out of Needs you.
#[test]
fn a_stop_the_developer_made_is_left_out() {
    let mut b = board();
    let (mine, _) = b.story("I stopped it", "running", "2026-10-01T00:00:00Z");
    b.session(
        &mine,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-01T01:00:00Z", "stopped_by_developer")),
    );
    let (crashed, _) = b.story("It crashed", "running", "2026-10-01T00:00:00Z");
    let dead = b.session(
        &crashed,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-01T02:00:00Z", "crash")),
    );

    let items = b.list();
    assert_eq!(kinds(&items), vec![NeedsYouKind::Stopped]);
    assert_eq!(items[0].record.id.as_deref(), Some(crashed.as_str()));
    assert_eq!(items[0].session_id.as_deref(), Some(dead.as_str()));
    assert_eq!(items[0].ending_reason.as_deref(), Some("crash"));
    assert_eq!(items[0].since, "2026-10-01T02:00:00Z");
    assert!(!items[0].missing_worktree);
}

/// A Running Story whose session is live is not Stopped, and a Story that never started is not either.
#[test]
fn a_live_or_unstarted_story_is_not_stopped() {
    let mut b = board();
    let (live, _) = b.story("Working", "running", "2026-10-01T00:00:00Z");
    b.session(&live, "2026-10-01T00:00:00Z", None);
    b.story("Ready", "ready", "2026-10-01T00:00:00Z");
    assert!(b.list().is_empty());
}

/// Issue #156: a missing worktree (`query::recovery`) is a Stopped-kind item whose action is Recreate. It
/// replaces the Story's other Story items, so one Story is never two rows asking two things.
#[test]
fn a_missing_worktree_is_a_stopped_item_with_recreate() {
    let mut b = board();
    let (s, _) = b.story("Lost its tree", "running", "2026-10-01T00:00:00Z");
    b.session(
        &s,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-01T05:00:00Z", "crash")),
    );
    b.worktree(&s, "missing", "2026-10-01T00:00:00Z");
    let (fine, _) = b.story("Its tree is fine", "in_review", "2026-10-01T00:00:00Z");
    b.worktree(&fine, "active", "2026-10-01T00:00:00Z");
    let (gone, _) = b.story("Merged long ago", "merged", "2026-10-01T00:00:00Z");
    b.worktree(&gone, "missing", "2026-10-01T00:00:00Z");

    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![NeedsYouKind::Stopped, NeedsYouKind::Review]
    );
    assert_eq!(items[0].record.id.as_deref(), Some(s.as_str()));
    assert!(items[0].missing_worktree, "its action is Recreate");
}

#[test]
fn stories_in_review_are_oldest_hand_off_first() {
    let mut b = board();
    let (late, _) = b.story("Late", "in_review", "2026-10-01T00:00:00Z");
    b.session(
        &late,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-03T00:00:00Z", "handed_off")),
    );
    let (early, _) = b.story("Early", "in_review", "2026-10-09T00:00:00Z");
    b.session(
        &early,
        "2026-10-01T00:00:00Z",
        Some(("2026-10-02T00:00:00Z", "handed_off")),
    );
    // Moved to In review by hand: no session, so its age is when the Story last changed.
    let (by_hand, _) = b.story("By hand", "in_review", "2026-10-02T12:00:00Z");

    let items = b.list();
    let ids: Vec<&str> = items
        .iter()
        .map(|i| i.record.id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, vec![early.as_str(), by_hand.as_str(), late.as_str()]);
    assert!(items.iter().all(|i| i.kind == NeedsYouKind::Review));
}

/// Notes from #134: an Epic at six of six Stories merged still reads In progress, with no sign it waits
/// on the developer. Needs you lists it, mirroring `epicExitTestConfirmable`.
#[test]
fn an_epic_whose_stories_are_all_merged_or_dropped_asks_to_confirm_its_exit_test() {
    let mut b = board();
    let epic_id = b.epic_id.clone();
    b.conn
        .execute(
            "UPDATE epics SET state = 'ready', exit_test = 'Cyril sees it' WHERE id = ?1",
            params![epic_id],
        )
        .unwrap();
    b.story("Merged", "merged", "2026-10-01T00:00:00Z");
    b.story("Dropped", "dropped", "2026-10-02T00:00:00Z");

    // Not yet: an Epic with a Story still open, one still in Shaping, one with no Story, a Done one.
    let open = b.epic("Still open");
    b.conn
        .execute(
            "UPDATE epics SET state = 'ready' WHERE id = ?1",
            params![open],
        )
        .unwrap();
    b.story_in(&open, "Merged", "merged", "2026-10-01T00:00:00Z");
    b.story_in(&open, "Running", "running", "2026-10-01T00:00:00Z");
    let shaping = b.epic("Shaping");
    b.story_in(&shaping, "Merged", "merged", "2026-10-01T00:00:00Z");
    let empty = b.epic("Empty");
    b.conn
        .execute(
            "UPDATE epics SET state = 'ready' WHERE id = ?1",
            params![empty],
        )
        .unwrap();
    let done = b.epic("Done");
    b.story_in(&done, "Merged", "merged", "2026-10-01T00:00:00Z");
    b.conn
        .execute(
            "UPDATE epics SET state = 'done' WHERE id = ?1",
            params![done],
        )
        .unwrap();

    let items: Vec<NeedsYouItem> = b
        .list()
        .into_iter()
        .filter(|i| i.kind == NeedsYouKind::ConfirmExitTest)
        .collect();
    assert_eq!(items.len(), 1, "{items:?}");
    let item = &items[0];
    assert_eq!(item.record.kind, "epic");
    assert_eq!(item.record.id.as_deref(), Some(epic_id.as_str()));
    assert_eq!(item.exit_test.as_deref(), Some("Cyril sees it"));
    assert_eq!(item.milestone_title.as_deref(), Some("Board and review"));
    assert_eq!(
        item.since, "2026-10-02T00:00:00Z",
        "it has waited since its last Story closed"
    );
}

/// Mirrors `milestoneExitTestConfirmable`: open, and every Epic Done with a Dropped one left out.
#[test]
fn a_milestone_whose_epics_are_all_done_asks_to_confirm_its_exit_test() {
    let mut b = board();
    let epic_id = b.epic_id.clone();
    let dropped = b.epic("Dropped one");
    b.conn
        .execute(
            "UPDATE milestones SET state = 'ready' WHERE id = ?1",
            params![b.milestone_id],
        )
        .unwrap();
    b.conn
        .execute(
            "UPDATE epics SET state = 'done', updated_at = '2026-10-05T00:00:00Z' WHERE id = ?1",
            params![epic_id],
        )
        .unwrap();
    b.conn
        .execute(
            "UPDATE epics SET state = 'dropped' WHERE id = ?1",
            params![dropped],
        )
        .unwrap();
    let other =
        milestone::create_milestone(&mut b.conn, &b.project_id, &b.actor_id, "Not yet", None)
            .unwrap();
    epic::create_epic(&mut b.conn, &b.actor_id, &other.id, "Open").unwrap();

    let items = b.list();
    assert_eq!(kinds(&items), vec![NeedsYouKind::ConfirmExitTest]);
    assert_eq!(items[0].record.kind, "milestone");
    assert_eq!(items[0].record.id.as_deref(), Some(b.milestone_id.as_str()));
    assert_eq!(items[0].record.state.as_deref(), Some("in_progress"));
    assert_eq!(
        items[0].exit_test.as_deref(),
        Some("A Story merges in Flywheel alone")
    );
    assert_eq!(items[0].since, "2026-10-05T00:00:00Z");
}

/// Notes from #134: when a launch fails, the Round waits with no session. A held Round, an open Round
/// whose session died, one never launched and a pending roadmap Round are each an item; an open Round a
/// live session is still working on is not waiting on anyone.
#[test]
fn rounds_waiting_with_or_without_a_live_session_are_items() {
    let mut b = board();
    let held_epic = b.epic("Held");
    let held_session = b.shaping_session(Some(&held_epic), None, true);
    let held = b.open_round(
        Some(&held_epic),
        Some(&held_session),
        true,
        "2026-10-01T00:00:00Z",
    );

    let dead_epic = b.epic("Dead session");
    let dead_session = b.shaping_session(Some(&dead_epic), None, false);
    let dead = b.open_round(
        Some(&dead_epic),
        Some(&dead_session),
        true,
        "2026-10-02T00:00:00Z",
    );

    let never_epic = b.epic("Never launched");
    let never = b.open_round(Some(&never_epic), None, false, "2026-10-03T00:00:00Z");

    let roadmap = b.open_round(None, None, false, "2026-10-04T00:00:00Z");

    let working_epic = b.epic("Working");
    let working_session = b.shaping_session(Some(&working_epic), None, true);
    b.open_round(
        Some(&working_epic),
        Some(&working_session),
        false,
        "2026-10-00T00:00:00Z",
    );

    let items = b.list();
    assert!(items.iter().all(|i| i.kind == NeedsYouKind::ShapingRound));
    let rounds: Vec<&str> = items
        .iter()
        .map(|i| i.round.as_ref().unwrap().round_id.as_str())
        .collect();
    assert_eq!(
        rounds,
        vec![
            held.as_str(),
            dead.as_str(),
            never.as_str(),
            roadmap.as_str()
        ]
    );
    let waiting: Vec<bool> = items
        .iter()
        .map(|i| i.round.as_ref().unwrap().waiting_on_you)
        .collect();
    assert_eq!(
        waiting,
        vec![true, false, false, false],
        "only the held Round is Waiting on you"
    );
    assert_eq!(items[0].record.kind, "epic");
    assert_eq!(items[0].record.id.as_deref(), Some(held_epic.as_str()));
    assert_eq!(items[3].record.kind, "roadmap");
    assert_eq!(items[3].record.id, None);
}

/// The ranking is total: equal ages fall back to the item id, so two reads agree byte for byte.
#[test]
fn equal_ages_are_ordered_by_id_and_reads_are_deterministic() {
    let mut b = board();
    for title in ["One", "Two", "Three", "Four"] {
        b.story(title, "in_review", "2026-10-01T00:00:00Z");
    }
    let first = b.list();
    let ids: Vec<String> = first.iter().map(|i| i.id.clone()).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);
    assert_eq!(first, b.list());
}

/// Another project's work never shows here.
#[test]
fn another_projects_items_stay_out() {
    let mut b = board();
    b.story("Here", "in_review", "2026-10-01T00:00:00Z");
    let other = flywheel_core::domain::project::create_project(
        &mut b.conn,
        &b.actor_id,
        "Other",
        "/other",
        "OTH",
        "main",
    )
    .unwrap();
    let m = milestone::create_milestone(&mut b.conn, &other.id, &b.actor_id, "M", None).unwrap();
    let e = epic::create_epic(&mut b.conn, &b.actor_id, &m.id, "E").unwrap();
    let s = story::create_story(&mut b.conn, &b.actor_id, &e.id, "There").unwrap();
    b.conn
        .execute(
            "UPDATE stories SET state = 'in_review' WHERE id = ?1",
            params![s.id],
        )
        .unwrap();
    let items = b.list();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].record.title, "Here");
}

/// Issue #163: a Proposal from execution that changes what a Story is judged on.
impl Board {
    /// A pending Proposal filed by session `session_id` on the Board's Epic, at `at`.
    fn filed(
        &mut self,
        session_id: Option<&str>,
        verb: &str,
        target: &str,
        target_id: Option<&str>,
        payload: serde_json::Value,
        at: &str,
    ) -> String {
        use flywheel_core::domain::proposal::{
            file_proposal, NewProposal, ProposalTarget, ProposalVerb,
        };
        let filed = file_proposal(
            &mut self.conn,
            &self.actor_id,
            &NewProposal {
                project_id: &self.project_id,
                session_id,
                epic_id: Some(&self.epic_id),
                verb: ProposalVerb::parse(verb).unwrap(),
                target: ProposalTarget::parse(target).unwrap(),
                target_id,
                payload,
                rationale: Some("the criterion misses the empty line"),
            },
        )
        .expect("file_proposal");
        self.conn
            .execute(
                "UPDATE proposals SET created_at = ?1, evidence = 'src/parser.rs:42' WHERE id = ?2",
                params![at, filed.id],
            )
            .unwrap();
        filed.id
    }
}

/// Spec §2 and §5: a judged-on change is its own item at once, ranked with Review and mixed with it by
/// age, whatever else waits.
#[test]
fn a_judged_on_proposal_is_its_own_item_ranked_with_review() {
    let mut b = board();
    let (running, running_key) = b.story("Parser", "running", "2026-10-01T00:00:00Z");
    let live = b.session(&running, "2026-10-01T00:00:00Z", None);
    let criterion = flywheel_core::domain::acceptance_criterion::create_criterion(
        &mut b.conn,
        &b.actor_id,
        &running,
        "Parses a line",
    )
    .unwrap();
    flywheel_core::domain::check::set_check(
        &mut b.conn,
        &b.actor_id,
        &criterion.id,
        "cargo test parser",
        None,
    )
    .unwrap();

    let (old_review, _) = b.story("Handed off early", "in_review", "2026-10-02T00:00:00Z");
    let (new_review, _) = b.story("Handed off late", "in_review", "2026-10-06T00:00:00Z");
    let amend = b.filed(
        Some(&live),
        "amend",
        "criterion",
        Some(&criterion.id),
        serde_json::json!({ "criterion_id": criterion.id, "statement": "Parses an empty line", "check_command": "cargo test empty" }),
        "2026-10-04T00:00:00Z",
    );
    let epic_id = b.epic_id.clone();
    b.conn
        .execute(
            "UPDATE epics SET scope = 'Parse a line' WHERE id = ?1",
            params![epic_id],
        )
        .unwrap();
    let spec = b.filed(
        Some(&live),
        "amend",
        "epic",
        Some(&epic_id),
        serde_json::json!({ "field": "scope", "text": "Parse every line" }),
        "2026-10-05T00:00:00Z",
    );
    let (stopped, _) = b.story("Crashed", "running", "2026-10-09T00:00:00Z");
    b.session(
        &stopped,
        "2026-10-09T00:00:00Z",
        Some(("2026-10-09T01:00:00Z", "crash")),
    );

    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![
            NeedsYouKind::Stopped,
            NeedsYouKind::Review,
            NeedsYouKind::JudgedOn,
            NeedsYouKind::JudgedOn,
            NeedsYouKind::Review
        ]
    );
    assert_eq!(NeedsYouKind::JudgedOn.rank(), NeedsYouKind::Review.rank());
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids[1..],
        [
            old_review.as_str(),
            amend.as_str(),
            spec.as_str(),
            new_review.as_str()
        ]
    );

    let item = &items[2];
    assert_eq!(item.since, "2026-10-04T00:00:00Z");
    assert_eq!(
        item.record.kind, "story",
        "an amended criterion is about its Story"
    );
    assert_eq!(item.record.id.as_deref(), Some(running.as_str()));
    let change = item
        .judged_on
        .as_ref()
        .expect("the item carries the change");
    assert_eq!(change.proposal_id, amend);
    assert_eq!(change.change, "amend_criterion");
    assert_eq!(change.criterion_id.as_deref(), Some(criterion.id.as_str()));
    assert_eq!(
        (change.before.as_deref(), change.after.as_str()),
        (Some("Parses a line"), "Parses an empty line")
    );
    assert_eq!(
        (
            change.check_before.as_deref(),
            change.check_after.as_deref()
        ),
        (Some("cargo test parser"), Some("cargo test empty"))
    );
    assert_eq!(
        change.rationale.as_deref(),
        Some("the criterion misses the empty line")
    );
    assert_eq!(change.evidence.as_deref(), Some("src/parser.rs:42"));
    assert_eq!(change.filed_by.as_deref(), Some(running_key.as_str()));
    assert_eq!(change.payload["statement"], "Parses an empty line");

    let item = &items[3];
    assert_eq!(
        item.record.kind, "epic",
        "an amended Epic spec is about its Epic"
    );
    assert_eq!(item.record.id.as_deref(), Some(epic_id.as_str()));
    let change = item.judged_on.as_ref().unwrap();
    assert_eq!(change.change, "amend_epic_spec");
    assert_eq!(change.field.as_deref(), Some("scope"));
    assert_eq!(
        (change.before.as_deref(), change.after.as_str()),
        (Some("Parse a line"), "Parse every line")
    );
}

/// Only a pending judged-on Proposal is an item. Every other Proposal from execution waits in the
/// Proposals row (#162), a shaping session's Epic spec change in its Round, and a decided or withdrawn
/// one waits on no one. The New Story waits in the Proposals row.
#[test]
fn only_pending_judged_on_proposals_are_items() {
    let mut b = board();
    let (running, _) = b.story("Parser", "running", "2026-10-01T00:00:00Z");
    let live = b.session(&running, "2026-10-01T00:00:00Z", None);
    let epic_id = b.epic_id.clone();
    let at = "2026-10-02T00:00:00Z";
    b.filed(
        Some(&live),
        "create",
        "story",
        None,
        serde_json::json!({ "title": "Recovery" }),
        at,
    );
    b.filed(
        None,
        "amend",
        "epic",
        Some(&epic_id),
        serde_json::json!({ "field": "scope", "text": "By hand" }),
        at,
    );
    let shaping = b.shaping_session(Some(&epic_id), None, false);
    b.filed(
        Some(&shaping),
        "amend",
        "epic",
        Some(&epic_id),
        serde_json::json!({ "field": "scope", "text": "In shaping" }),
        at,
    );
    for state in ["accepted", "rejected", "withdrawn"] {
        let id = b.filed(
            Some(&live),
            "amend",
            "epic",
            Some(&epic_id),
            serde_json::json!({ "field": "problem", "text": state }),
            at,
        );
        let decided_by = (state != "withdrawn").then(|| b.actor_id.clone());
        let withdrawn_at = (state == "withdrawn").then_some(at);
        b.conn
            .execute(
                "UPDATE proposals SET state = ?1, decided_by = ?2, withdrawn_at = ?3 WHERE id = ?4",
                params![state, decided_by, withdrawn_at, id],
            )
            .unwrap();
    }
    // A pending judged-on change is its own item and never counted in the Proposals row (#162).
    let criterion = flywheel_core::domain::acceptance_criterion::create_criterion(
        &mut b.conn,
        &b.actor_id,
        &running,
        "Parses a line",
    )
    .unwrap();
    let judged = b.filed(
        Some(&live),
        "amend",
        "criterion",
        Some(&criterion.id),
        serde_json::json!({ "criterion_id": criterion.id, "statement": "Parses an empty line" }),
        at,
    );
    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![NeedsYouKind::JudgedOn, NeedsYouKind::Proposals],
        "{items:?}"
    );
    assert_eq!(items[0].id, judged);
    assert_eq!(
        items[1].proposals.as_ref().unwrap().count,
        1,
        "only the New Story awaits triage"
    );
}

/// Decision #2094: every kind is one row of one table, and the ranks are the documented order, with
/// rank 5 held for the Epic Proposal.
#[test]
fn the_kind_table_holds_each_kinds_rank_and_label_once() {
    let mut names: Vec<&str> = KINDS.iter().map(|k| k.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), KINDS.len(), "a kind name is written once");
    let ranked: Vec<(&str, u8)> = KINDS.iter().map(|k| (k.name, k.rank)).collect();
    assert_eq!(
        ranked,
        vec![
            ("gated_action", 1),
            ("permission_request", 1),
            ("question", 1),
            ("escalated", 2),
            ("parked", 3),
            ("stopped", 4),
            ("review", 6),
            ("judged_on", 6),
            ("yours", 7),
            ("confirm_exit_test", 8),
            ("proposals", 9),
            ("shaping_round", 10),
        ]
    );
    assert_eq!(EPIC_PROPOSAL_RANK, 5);
    assert!(
        KINDS.iter().all(|k| k.rank != EPIC_PROPOSAL_RANK),
        "rank 5 is the Epic Proposal's"
    );
    for k in KINDS {
        assert_eq!(k.kind.rank(), k.rank);
        assert_eq!(k.kind.as_str(), k.name);
        assert_eq!(k.kind.label(), k.label);
    }
}

impl Board {
    fn corrections(&mut self, story_id: &str, n: usize) {
        for i in 0..n {
            append_correction(
                &self.conn,
                &self.actor_id,
                story_id,
                None,
                &format!("fix {i}"),
            )
            .unwrap();
        }
    }

    fn park(&mut self, story_id: &str, reason: &str, at: &str) {
        self.conn
            .execute(
                "UPDATE stories SET parked_at = ?1, parked_reason = ?2 WHERE id = ?3",
                params![at, reason, story_id],
            )
            .unwrap();
    }

    fn prepare_only(&mut self, story_id: &str) {
        self.conn
            .execute(
                "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
                params![story_id],
            )
            .unwrap();
    }
}

/// Spec §13 and decision #2094: Escalated (2), Parked (3) and Yours (7) rank among today's kinds in the
/// documented order, whatever their ages, and each carries the payload its row names.
#[test]
fn escalated_parked_and_yours_rank_with_the_old_kinds_and_carry_their_payload() {
    let mut b = board();
    let round_epic = b.epic("Rounds");
    b.open_round(Some(&round_epic), None, false, "2026-10-01T00:00:00Z");

    let (yours, _) = b.story("Yours to merge", "ready", "2026-10-02T00:00:00Z");
    b.prepare_only(&yours);

    let (review, _) = b.story("Handed off", "in_review", "2026-10-03T00:00:00Z");
    b.session(
        &review,
        "2026-10-03T00:00:00Z",
        Some(("2026-10-03T01:00:00Z", "handed_off")),
    );

    let (stopped, _) = b.story("Crashed", "running", "2026-10-04T00:00:00Z");
    b.session(
        &stopped,
        "2026-10-04T00:00:00Z",
        Some(("2026-10-04T01:00:00Z", "crash")),
    );

    let (parked, _) = b.story("Wants a one-way call", "running", "2026-10-05T00:00:00Z");
    b.session(
        &parked,
        "2026-10-05T00:00:00Z",
        Some(("2026-10-05T01:00:00Z", "ended_without_hand_off")),
    );
    b.park(&parked, "Bash: terraform apply", "2026-10-05T02:00:00Z");

    let (escalated, _) = b.story("Fails again", "in_review", "2026-10-06T00:00:00Z");
    b.corrections(&escalated, 3);

    let (waiting, _) = b.story("Asks", "running", "2026-10-07T00:00:00Z");
    let live = b.session(&waiting, "2026-10-07T00:00:00Z", None);
    b.request(
        &live,
        &waiting,
        "Bash",
        r#"{"command":"ls"}"#,
        None,
        "2026-10-07T01:00:00Z",
    );

    let items = b.list();
    assert_eq!(
        kinds(&items),
        vec![
            NeedsYouKind::PermissionRequest,
            NeedsYouKind::Escalated,
            NeedsYouKind::Parked,
            NeedsYouKind::Stopped,
            NeedsYouKind::Review,
            NeedsYouKind::Yours,
            NeedsYouKind::ShapingRound,
        ],
        "the Escalated and Parked Stories stand in for their Review and Stopped items"
    );
    for item in &items {
        assert!(
            item.kind.spec().payload.is_carried_by(item),
            "{:?} carries its payload",
            item.kind
        );
    }
    assert_ne!(Payload::Escalation, Payload::Parked);

    let escalation = items[1].escalation.as_ref().expect("Escalated payload");
    assert_eq!(escalation.corrections, 3);
    assert_eq!(
        escalation
            .last_correction
            .as_deref()
            .map(|t| t.starts_with("fix")),
        Some(true)
    );
    assert_eq!(items[1].id, escalated);
    let last: String = b
        .conn
        .query_row(
            "SELECT MAX(recorded_at) FROM run_ledger WHERE subject_id = ?1 AND kind = 'correction'",
            params![escalated],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        items[1].since, last,
        "it has waited since its last correction"
    );

    let reason = &items[2].parked.as_ref().expect("Parked payload").reason;
    assert_eq!(reason, "Bash: terraform apply");
    assert_eq!(items[2].id, parked);
    assert_eq!(items[2].since, "2026-10-05T02:00:00Z");

    let own = items[5].yours.as_ref().expect("Yours payload");
    assert_eq!(own.epic_title, "Roster and Needs you");
    assert_eq!(items[5].id, yours);
}

#[test]
fn a_story_escalates_only_at_its_third_correction_and_only_while_open() {
    let mut b = board();
    let (two, _) = b.story("Two corrections", "running", "2026-10-01T00:00:00Z");
    b.corrections(&two, 2);
    let (merged, _) = b.story("Merged after three", "merged", "2026-10-02T00:00:00Z");
    b.corrections(&merged, 3);
    assert!(
        b.list().is_empty(),
        "two corrections, or a merged Story, do not escalate"
    );

    b.corrections(&two, 1);
    assert_eq!(kinds(&b.list()), vec![NeedsYouKind::Escalated]);
}

#[test]
fn a_story_both_escalated_and_parked_is_one_item_the_escalation() {
    let mut b = board();
    let (id, _) = b.story("Both", "running", "2026-10-01T00:00:00Z");
    b.corrections(&id, 3);
    b.park(&id, "needs a call", "2026-10-02T00:00:00Z");
    assert_eq!(kinds(&b.list()), vec![NeedsYouKind::Escalated]);
}

#[test]
fn only_a_ready_prepare_only_story_is_yours() {
    let mut b = board();
    let (plain, _) = b.story("Plain", "ready", "2026-10-01T00:00:00Z");
    let _ = plain;
    let (shaping, _) = b.story("Still shaping", "shaping", "2026-10-01T00:00:00Z");
    b.prepare_only(&shaping);
    assert!(b.list().is_empty());
    let (ready, _) = b.story("One-way", "ready", "2026-10-01T00:00:00Z");
    b.prepare_only(&ready);
    assert_eq!(kinds(&b.list()), vec![NeedsYouKind::Yours]);
}

/// A learning-edge Proposal (no session; payload source `learning_edge`) awaits triage in the same
/// Proposals row as the others.
#[test]
fn a_learning_edge_proposal_counts_in_the_proposals_row() {
    let b = board();
    b.conn
        .execute(
            "INSERT INTO proposals (id, project_id, session_id, epic_id, verb, target_type, payload, state, \
             created_by, created_at) VALUES (?1, ?2, NULL, ?3, 'amend', 'epic', '{\"source\":\"learning_edge\"}', \
             'pending', ?4, '2026-10-01T00:00:00Z')",
            params![new_id(), b.project_id, b.epic_id, b.actor_id],
        )
        .unwrap();
    let items = b.list();
    assert_eq!(kinds(&items), vec![NeedsYouKind::Proposals]);
    assert_eq!(items[0].proposals.as_ref().unwrap().count, 1);
}
