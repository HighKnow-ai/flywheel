//! The retro pass (decision 2103): at most 3 cited learning-edge Proposals per run, weekly and on each
//! Escalation, filed by the system or Autopilot and never by the Developer.

mod common;

use common::{new_story, seeded_project};
use flywheel_core::autopilot::apply::record_skip;
use flywheel_core::domain::actor::{local_human_actor_id, system_actor};
use flywheel_core::domain::authority::AUTOPILOT_ACTOR_ID;
use flywheel_core::domain::proposal::{
    accept_proposal, file_proposal, pending_proposals, reject_proposal, NewProposal, Proposal,
    ProposalTarget, ProposalVerb,
};
use flywheel_core::domain::retro::{run_due, Trigger, MAX_PROPOSALS_PER_PASS};
use flywheel_core::domain::run_ledger::append_correction;
use flywheel_core::timestamp::{format_rfc3339, now_rfc3339};
use jiff::{SignedDuration, Timestamp};
use rusqlite::Connection;

fn after(days: i64) -> String {
    let at = Timestamp::now()
        .checked_add(SignedDuration::from_hours(24 * days))
        .unwrap();
    format_rfc3339(at)
}

fn tick() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

fn correct(conn: &Connection, actor: &str, story_id: &str, note: &str) -> String {
    tick();
    append_correction(conn, actor, story_id, None, note).unwrap()
}

fn citations(p: &Proposal) -> Vec<String> {
    p.payload["citations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap().to_string())
        .collect()
}

fn first_pass(conn: &mut Connection, project_id: &str) {
    let passes = run_due(conn, project_id, &now_rfc3339()).unwrap();
    assert_eq!(passes.len(), 1, "the first weekly pass");
    tick();
}

#[test]
fn a_week_with_five_distinct_failures_files_exactly_three_cited_proposals() {
    let (mut conn, human, project) = seeded_project();
    first_pass(&mut conn, &project.id);
    let a = new_story(&mut conn, &project.id, &human, "A");
    let b = new_story(&mut conn, &project.id, &human, "B");
    let c = new_story(&mut conn, &project.id, &human, "C");
    let a_run = correct(&conn, &human, &a.id, "wrong scope");
    correct(&conn, &human, &a.id, "wrong scope again");
    correct(&conn, &human, &b.id, "missed a case");
    record_skip(&conn, &c.id, "the Context packet is too large").unwrap();
    conn.execute(
        "UPDATE stories SET parked_at = ?1, parked_reason = 'needs a one-way decision' WHERE id = ?2",
        rusqlite::params![now_rfc3339(), c.id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO rate_limit_facts (project_id, limit_type, status, observed_at) VALUES (?1, 'five_hour', 'rejected', ?2)",
        rusqlite::params![project.id, now_rfc3339()],
    )
    .unwrap();

    let passes = run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert_eq!(passes.len(), 0, "the week is not over");
    let passes = run_due(&mut conn, &project.id, &after(8)).unwrap();
    assert_eq!(passes.len(), 1);
    assert_eq!(passes[0].proposals.len(), MAX_PROPOSALS_PER_PASS);

    let pending = pending_proposals(&conn, &project.id).unwrap();
    assert_eq!(pending.len(), 3);
    for p in &pending {
        assert_eq!(p.payload["source"], "learning_edge");
        assert!(!citations(p).is_empty(), "{:?}", p.payload);
        assert!(p.session_id.is_none());
    }
    let top = pending
        .iter()
        .find(|p| p.payload["signature"] == format!("correction:{}", a.id))
        .expect("the Story corrected twice ranks first");
    assert!(citations(top).contains(&a.key));
    assert!(citations(top).contains(&format!("run {a_run}")));
}

#[test]
fn every_proposal_is_the_systems_or_autopilots_never_the_developers() {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "A");
    correct(&conn, &human, &a.id, "wrong scope");
    run_due(&mut conn, &project.id, &after(1)).unwrap();
    let system = system_actor(&conn).unwrap().id;
    for p in pending_proposals(&conn, &project.id).unwrap() {
        let by: String = conn
            .query_row(
                "SELECT created_by FROM proposals WHERE id = ?1",
                [&p.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(by, local_human_actor_id(&conn).unwrap());
        assert_eq!(by, system);
        assert_eq!(p.decided_by, None);
    }
}

#[test]
fn an_escalation_raises_one_pass_that_files_at_most_three() {
    let (mut conn, human, project) = seeded_project();
    first_pass(&mut conn, &project.id);
    let stories: Vec<_> = ["A", "B", "C", "D"]
        .iter()
        .map(|t| new_story(&mut conn, &project.id, &human, t))
        .collect();
    for s in &stories {
        correct(&conn, &human, &s.id, "wrong");
        record_skip(&conn, &s.id, &format!("reason {}", s.key)).unwrap();
    }
    correct(&conn, &human, &stories[0].id, "wrong");
    let third = correct(&conn, &human, &stories[0].id, "wrong");

    let passes = run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert_eq!(passes.len(), 1);
    assert_eq!(passes[0].trigger, Trigger::Escalation(third));
    assert_eq!(passes[0].proposals.len(), 3);
    for id in &passes[0].proposals {
        let by: String = conn
            .query_row(
                "SELECT created_by FROM proposals WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(by, AUTOPILOT_ACTOR_ID);
    }
    assert!(run_due(&mut conn, &project.id, &now_rfc3339())
        .unwrap()
        .is_empty());
}

#[test]
fn a_second_pass_with_nothing_new_files_nothing() {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "A");
    correct(&conn, &human, &a.id, "wrong");
    let first = run_due(&mut conn, &project.id, &after(1)).unwrap();
    assert_eq!(first[0].proposals.len(), 1);
    let second = run_due(&mut conn, &project.id, &after(9)).unwrap();
    assert_eq!(second.len(), 1);
    assert!(second[0].proposals.is_empty());
    assert_eq!(pending_proposals(&conn, &project.id).unwrap().len(), 1);
}

#[test]
fn a_missed_week_is_caught_up_once() {
    let (mut conn, _human, project) = seeded_project();
    first_pass(&mut conn, &project.id);
    assert!(run_due(&mut conn, &project.id, &after(3))
        .unwrap()
        .is_empty());
    assert_eq!(
        run_due(&mut conn, &project.id, &after(30)).unwrap().len(),
        1
    );
    assert!(run_due(&mut conn, &project.id, &after(31))
        .unwrap()
        .is_empty());
}

#[test]
fn a_signal_with_a_pending_proposal_is_not_filed_again() {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "A");
    correct(&conn, &human, &a.id, "wrong");
    run_due(&mut conn, &project.id, &after(1)).unwrap();
    correct(&conn, &human, &a.id, "wrong again");
    let passes = run_due(&mut conn, &project.id, &after(9)).unwrap();
    assert!(
        passes[0].proposals.is_empty(),
        "the first Proposal still awaits the Developer"
    );
}

fn rejected_story() -> (Connection, String, String, String) {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "A");
    correct(&conn, &human, &a.id, "wrong");
    let first = run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert_eq!(first[0].proposals.len(), 1);
    (conn, human, project.id, a.id)
}

#[test]
fn a_rejected_signal_stays_quiet_on_rows_older_than_the_rejection() {
    let (mut conn, human, project_id, story_id) = rejected_story();
    correct(&conn, &human, &story_id, "wrong once more");
    tick();
    let pending = pending_proposals(&conn, &project_id).unwrap();
    reject_proposal(&mut conn, &human, &pending[0].id, Some("no")).unwrap();
    let passes = run_due(&mut conn, &project_id, &after(8)).unwrap();
    assert!(passes[0].proposals.is_empty());
}

#[test]
fn a_rejected_signal_returns_with_rows_newer_than_the_rejection() {
    let (mut conn, human, project_id, story_id) = rejected_story();
    tick();
    let pending = pending_proposals(&conn, &project_id).unwrap();
    reject_proposal(&mut conn, &human, &pending[0].id, Some("no")).unwrap();
    correct(&conn, &human, &story_id, "wrong once more");
    let passes = run_due(&mut conn, &project_id, &after(8)).unwrap();
    assert_eq!(passes[0].proposals.len(), 1);
}

#[test]
fn the_developer_accepts_a_proposal_and_nothing_else_changes() {
    let (mut conn, human, project_id, _story_id) = rejected_story();
    let pending = pending_proposals(&conn, &project_id).unwrap();
    let before: i64 = conn
        .query_row("SELECT COUNT(*) FROM stories", [], |r| r.get(0))
        .unwrap();
    accept_proposal(&mut conn, &human, &pending[0].id).unwrap();
    let after: i64 = conn
        .query_row("SELECT COUNT(*) FROM stories", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, after);
    assert!(pending_proposals(&conn, &project_id).unwrap().is_empty());
}

#[test]
fn a_session_never_files_a_learning_edge_proposal() {
    let (mut conn, _human, project) = seeded_project();
    let agent = flywheel_core::domain::session::agent_actor_id(&conn).unwrap();
    let refused = file_proposal(
        &mut conn,
        &agent,
        &NewProposal {
            project_id: &project.id,
            session_id: Some("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            epic_id: None,
            verb: ProposalVerb::Create,
            target: ProposalTarget::GlossaryTerm,
            target_id: None,
            payload: serde_json::json!({"source": "learning_edge", "kind": "lint_rule", "title": "t", "signature": "s", "citations": ["FLY-1"]}),
            rationale: None,
        },
    );
    assert!(refused.unwrap_err().to_string().contains("learning-edge"));
}
