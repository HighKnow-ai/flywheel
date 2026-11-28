//! A Story's spend (#2117, decision #2109): a line and a cap set in Shaping and approved with the
//! Epic's Accept; the cap minus the ledger becomes an unattended session's `--max-budget-usd`; a
//! Start with nothing left is refused; a session that reports spend past the cap parks the Story; and
//! every ledger row is marked estimate or measured.

mod common;

use std::collections::HashMap;

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::authority::grant_epic;
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::epic_proposal::{
    accept_epic_proposal, epic_proposal, submit_epic_proposal,
};
use flywheel_core::domain::session::apply_session_closed;
use flywheel_core::domain::session_policy::parked_reason;
use flywheel_core::domain::story::{set_story_state, StoryState};
use flywheel_core::domain::story_spend::{
    append_spend, remaining, set_story_spend, spend_rows, spent_usd, story_spend, Basis, Remaining,
};
use flywheel_core::launch::{launch, Intent, LaunchPort, Launched, Mode, Refused};
use rusqlite::Connection;

#[derive(Default)]
struct RecordingPort {
    sent: Vec<serde_json::Value>,
}

impl LaunchPort for RecordingPort {
    fn find_claude(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn resolve_env(
        &mut self,
        _conn: &Connection,
        _project_id: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        Ok(HashMap::new())
    }
    fn merge_shim(
        &mut self,
        _env: &mut HashMap<String, String>,
        _run_id: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }
    fn send(&mut self, _repo_path: &str, request: &serde_json::Value) -> Result<(), String> {
        self.sent.push(request.clone());
        Ok(())
    }
}

const START: Intent<'static> = Intent::Start { instruction: "" };

/// A Ready Story under a live grant, with `cap` set while it was in Shaping.
fn granted_story(conn: &mut Connection, actor: &str, project: &str, cap: Option<f64>) -> String {
    let story = new_story(conn, project, actor, "Spend");
    set_story_spend(conn, actor, &story.id, cap.map(|c| c / 2.0), cap).unwrap();
    set_story_state(conn, actor, &story.id, StoryState::Ready).unwrap();
    grant_epic(conn, actor, &story.epic_id).unwrap();
    story.id
}

fn close_with_cost(conn: &mut Connection, run_id: &str, cost: f64) {
    apply_session_closed(
        conn,
        &serde_json::json!({
            "type": "session_closed", "runId": run_id, "reason": "completed",
            "result": { "totalCostUsd": cost },
        }),
    )
    .unwrap();
}

#[test]
fn an_unattended_session_gets_the_cap_minus_the_ledger_as_its_budget() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = granted_story(&mut conn, &actor, &project.id, Some(10.0));
        append_spend(&conn, &story, "session", 3.5, Basis::Measured, None).unwrap();
        let mut port = RecordingPort::default();

        launch(&mut conn, &mut port, &story, START, Mode::Unattended).unwrap();

        assert_eq!(port.sent.len(), 1);
        assert_eq!(port.sent[0]["maxBudgetUsd"], 6.5);
    });
}

#[test]
fn a_start_with_nothing_left_is_refused_with_the_reason_and_creates_nothing() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = granted_story(&mut conn, &actor, &project.id, Some(10.0));
        append_spend(&conn, &story, "session", 10.0, Basis::Estimate, None).unwrap();
        let mut port = RecordingPort::default();

        let Refused(reason) = launch(&mut conn, &mut port, &story, START, Mode::Unattended)
            .expect_err("a spent cap takes no Start");

        assert!(reason.contains("spend cap of $10.00 is spent"), "{reason}");
        assert!(port.sent.is_empty());
        let sessions: i64 = conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 0);
        assert_eq!(
            remaining(&conn, &story).unwrap(),
            Remaining::Spent {
                cap_usd: 10.0,
                spent_usd: 10.0
            }
        );
    });
}

#[test]
fn an_attended_start_and_a_story_with_no_cap_carry_no_budget() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let capped = new_story(&mut conn, &project.id, &actor, "Attended");
        set_story_spend(&mut conn, &actor, &capped.id, None, Some(4.0)).unwrap();
        set_story_state(&mut conn, &actor, &capped.id, StoryState::Ready).unwrap();
        let uncapped = granted_story(&mut conn, &actor, &project.id, None);
        let mut port = RecordingPort::default();

        launch(&mut conn, &mut port, &capped.id, START, Mode::Attended).unwrap();
        launch(&mut conn, &mut port, &uncapped, START, Mode::Unattended).unwrap();

        assert!(port.sent.iter().all(|r| r.get("maxBudgetUsd").is_none()));
    });
}

#[test]
fn a_session_that_reports_spend_past_the_cap_parks_the_story() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = granted_story(&mut conn, &actor, &project.id, Some(5.0));
        let mut port = RecordingPort::default();
        let Launched(first) =
            launch(&mut conn, &mut port, &story, START, Mode::Unattended).unwrap();

        close_with_cost(&mut conn, &first.run_id, 4.0);
        assert_eq!(parked_reason(&conn, &story).unwrap(), None);
        assert_eq!(remaining(&conn, &story).unwrap(), Remaining::Left(1.0));

        let Launched(second) = launch(
            &mut conn,
            &mut port,
            &story,
            Intent::Resume { note: "go on" },
            Mode::Unattended,
        )
        .unwrap();
        close_with_cost(&mut conn, &second.run_id, 1.5);

        let reason = parked_reason(&conn, &story).unwrap().expect("parked");
        assert!(
            reason.contains("$5.50") && reason.contains("$5.00"),
            "{reason}"
        );
        assert!(launch(
            &mut conn,
            &mut port,
            &story,
            Intent::Resume { note: "again" },
            Mode::Unattended
        )
        .is_err());
    });
}

#[test]
fn an_attended_session_past_the_cap_is_booked_and_never_parked() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &actor, "Attended");
        set_story_spend(&mut conn, &actor, &story.id, None, Some(1.0)).unwrap();
        set_story_state(&mut conn, &actor, &story.id, StoryState::Ready).unwrap();
        let mut port = RecordingPort::default();
        let Launched(run) = launch(&mut conn, &mut port, &story.id, START, Mode::Attended).unwrap();

        close_with_cost(&mut conn, &run.run_id, 2.0);

        assert_eq!(spent_usd(&conn, &story.id).unwrap(), 2.0);
        assert_eq!(parked_reason(&conn, &story.id).unwrap(), None);
    });
}

#[test]
fn ledger_rows_are_marked_estimate_or_measured_and_a_session_books_once() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = granted_story(&mut conn, &actor, &project.id, Some(50.0));
        let mut port = RecordingPort::default();
        let Launched(run) = launch(&mut conn, &mut port, &story, START, Mode::Unattended).unwrap();
        let event = serde_json::json!({
            "type": "session_closed", "runId": run.run_id, "reason": "completed",
            "result": { "totalCostUsd": 0.25 },
        });
        apply_session_closed(&mut conn, &event).unwrap();
        apply_session_closed(&mut conn, &event).unwrap();
        append_spend(
            &conn,
            &story,
            "hosted-job",
            0.062,
            Basis::Measured,
            Some("job-1"),
        )
        .unwrap();

        let rows = spend_rows(&conn, &story).unwrap();
        let marks: Vec<_> = rows.iter().map(|r| (r.source.as_str(), r.basis)).collect();
        assert_eq!(
            marks,
            [
                ("session", Basis::Estimate),
                ("hosted-job", Basis::Measured)
            ]
        );
        assert_eq!(rows[0].evidence_ref.as_deref(), Some(run.run_id.as_str()));
        let unmarked = conn.execute(
            "INSERT INTO run_ledger (id, subject_type, subject_id, kind, actor_id, verdict, started_at, recorded_at, spend_source, amount_usd, basis) \
             SELECT '01ARZ3NDEKTSV4RRFFQ69G5FAV', 'story', ?1, 'spend', actor_id, 'spent', 'x', 'x', 'session', 1.0, 'guess' FROM run_ledger LIMIT 1",
            [&story],
        );
        assert!(unmarked.is_err(), "a spend row is an estimate or measured");
    });
}

#[test]
fn the_cap_is_approved_with_the_epics_accept_and_frozen_after() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &actor, "Proposal");
        let criterion = create_criterion(&mut conn, &actor, &story.id, "It works.").unwrap();
        set_check(&mut conn, &actor, &criterion.id, "true", None).unwrap();
        set_story_spend(&mut conn, &actor, &story.id, Some(2.0), Some(8.0)).unwrap();
        submit_epic_proposal(&mut conn, &actor, &story.epic_id).unwrap();

        let view = epic_proposal(&conn, &story.epic_id).unwrap().unwrap();
        assert_eq!(view.stories[0].spend.line_usd, Some(2.0));
        assert_eq!(view.stories[0].spend.cap_usd, Some(8.0));
        assert!(!story_spend(&conn, &story.id).unwrap().cap_approved);

        accept_epic_proposal(&mut conn, &actor, &story.epic_id).unwrap();

        let spend = story_spend(&conn, &story.id).unwrap();
        assert_eq!((spend.cap_usd, spend.cap_approved), (Some(8.0), true));
        let refused = set_story_spend(&mut conn, &actor, &story.id, Some(1.0), Some(99.0));
        assert!(refused
            .unwrap_err()
            .to_string()
            .contains("approved with the Epic"));
    });
}

#[test]
fn a_line_over_its_cap_and_a_nonsense_figure_are_refused() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &actor, "Bad");
        for (line, cap) in [
            (Some(9.0), Some(3.0)),
            (None, Some(0.0)),
            (None, Some(f64::NAN)),
            (Some(-1.0), None),
        ] {
            assert!(set_story_spend(&mut conn, &actor, &story.id, line, cap).is_err());
        }
    });
}
