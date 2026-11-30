//! The Epic Proposal (#2116): Accept is the Developer's one decision and writes one grant; Send back
//! needs a note; the read model puts the exceptions first.

mod common;

use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::actor::system_actor;
use flywheel_core::domain::authority::{live_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::epic::get_epic;
use flywheel_core::domain::epic_proposal::{
    accept_epic_proposal, choose_for_story, epic_proposal, send_back_epic_proposal,
    submit_epic_proposal, waiting_epic_proposals, wave_numbers, ExceptionReason, ProposalChoice,
};
use flywheel_core::domain::stage::stages_for_epic;
use flywheel_core::domain::story::{create_story, get_story};
use flywheel_core::domain::story_blockers::{add_blocker, Blocker};
use rusqlite::{params, Connection};
use std::collections::BTreeMap;

struct Fixture {
    conn: Connection,
    human: String,
    epic_id: String,
    /// Checked, clean.
    clean: String,
    /// Criterion without a Check.
    no_check: String,
    /// Prepare-only.
    prepare_only: String,
}

fn story_with_criterion(f: &mut (Connection, String, String), title: &str, check: bool) -> String {
    let story = create_story(&mut f.0, &f.1, &f.2, title).unwrap();
    let criterion = create_criterion(&mut f.0, &f.1, &story.id, "It works.").unwrap();
    if check {
        set_check(&mut f.0, &f.1, &criterion.id, "true", None).unwrap();
    }
    story.id
}

fn fixture() -> Fixture {
    let (mut conn, human, project) = common::seeded_project();
    let first = common::new_story(&mut conn, &project.id, &human, "Clean");
    let epic_id = first.epic_id.clone();
    let mut parts = (conn, human, epic_id.clone());
    let c = create_criterion(&mut parts.0, &parts.1, &first.id, "It works.").unwrap();
    set_check(&mut parts.0, &parts.1, &c.id, "true", None).unwrap();
    let no_check = story_with_criterion(&mut parts, "No check", false);
    let prepare_only = story_with_criterion(&mut parts, "Prepare only", true);
    parts
        .0
        .execute(
            "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
            params![prepare_only],
        )
        .unwrap();
    let (mut conn, human, _) = parts;
    submit_epic_proposal(&mut conn, &human, &epic_id).unwrap();
    Fixture {
        conn,
        human,
        epic_id,
        clean: first.id,
        no_check,
        prepare_only,
    }
}

#[test]
fn the_read_model_puts_the_exceptions_first_and_counts_the_verdict() {
    let f = fixture();
    let view = epic_proposal(&f.conn, &f.epic_id).unwrap().unwrap();
    assert_eq!(view.verdict.total, 3);
    assert_eq!(view.verdict.autopilot, 1);
    assert_eq!(view.verdict.need_you, 2);
    let ids: Vec<&str> = view.exceptions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [f.prepare_only.as_str(), f.no_check.as_str()]);
    assert_eq!(view.exceptions[0].reasons, [ExceptionReason::PrepareOnly]);
    assert!(matches!(
        view.exceptions[1].reasons[0],
        ExceptionReason::NoCheck { .. }
    ));
    assert_eq!(view.stories.len(), 3);
    assert!(view.stories.iter().all(|s| s.wave == 1));
    assert_eq!(view.waves.len(), 1);
    assert_eq!(view.first_start_key.as_deref(), Some("FLY-2"));
    assert_eq!(waiting_epic_proposals(&f.conn).unwrap().len(), 1);
}

#[test]
fn a_settled_card_sorts_after_an_unsettled_one() {
    let mut f = fixture();
    choose_for_story(
        &mut f.conn,
        &f.human,
        &f.prepare_only,
        Some(ProposalChoice::Owner),
    )
    .unwrap();
    let view = epic_proposal(&f.conn, &f.epic_id).unwrap().unwrap();
    assert_eq!(view.exceptions[0].id, f.no_check);
    assert_eq!(view.verdict.need_you, 1);
    assert_eq!(view.verdict.with_you, 1);
}

#[test]
fn accept_writes_one_grant_and_makes_the_stories_ready_without_waiting_on_a_card() {
    let mut f = fixture();
    choose_for_story(
        &mut f.conn,
        &f.human,
        &f.no_check,
        Some(ProposalChoice::Shaping),
    )
    .unwrap();
    let accepted = accept_epic_proposal(&mut f.conn, &f.human, &f.epic_id).unwrap();
    assert_eq!(accepted.ready_story_ids.len(), 2);
    assert_eq!(accepted.shaping_story_ids, [f.no_check.clone()]);
    let grant = live_grant(&f.conn, &f.epic_id).unwrap().unwrap();
    assert_eq!(grant.id, accepted.grant_id);
    let grants: i64 = f
        .conn
        .query_row("SELECT COUNT(*) FROM grants", [], |r| r.get(0))
        .unwrap();
    assert_eq!(grants, 1);
    assert_eq!(
        get_epic(&f.conn, &f.epic_id).unwrap().unwrap().state,
        "ready"
    );
    assert_eq!(
        get_story(&f.conn, &f.clean).unwrap().unwrap().state,
        "ready"
    );
    assert_eq!(
        get_story(&f.conn, &f.prepare_only).unwrap().unwrap().state,
        "ready"
    );
    assert_eq!(
        get_story(&f.conn, &f.no_check).unwrap().unwrap().state,
        "shaping"
    );
    assert!(epic_proposal(&f.conn, &f.epic_id).unwrap().is_none());
    assert!(waiting_epic_proposals(&f.conn).unwrap().is_empty());
}

#[test]
fn accept_closes_the_epics_open_stages_in_its_transaction_with_events() {
    let mut f = fixture();
    let project: String = f
        .conn
        .query_row(
            "SELECT project_id FROM epics WHERE id = ?1",
            params![f.epic_id],
            |r| r.get(0),
        )
        .unwrap();
    f.conn
        .execute(
            "INSERT INTO stages (id, project_id, epic_id, kind, state, rank, opened_at)
             VALUES ('01STAGEOPEN000000000000000', ?1, ?2, 'criteria', 'open', 3, '2026-01-01T00:00:00.000+00:00')",
            params![project, f.epic_id],
        )
        .unwrap();
    accept_epic_proposal(&mut f.conn, &f.human, &f.epic_id).unwrap();
    let stages = stages_for_epic(&f.conn, &f.epic_id).unwrap();
    assert!(stages.iter().all(|s| s.state == "closed"));
    let closed: i64 = f
        .conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE event_type = 'stage.closed' AND stream_id = '01STAGEOPEN000000000000000' AND actor_id = ?1",
            params![f.human],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(closed, 1);
}

#[test]
fn an_unsettled_exception_stays_with_the_developer_on_accept() {
    let mut f = fixture();
    accept_epic_proposal(&mut f.conn, &f.human, &f.epic_id).unwrap();
    let held: bool = f
        .conn
        .query_row(
            "SELECT prepare_only FROM stories WHERE id = ?1",
            params![f.no_check],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        held,
        "Autopilot never merges a Story that stays with the Developer"
    );
    assert_eq!(
        get_story(&f.conn, &f.no_check).unwrap().unwrap().state,
        "ready"
    );
}

#[test]
fn accept_is_the_developers_act_and_autopilot_and_agents_are_refused() {
    let mut f = fixture();
    let system = system_actor(&f.conn).unwrap().id;
    for actor in [
        AUTOPILOT_ACTOR_ID.to_string(),
        system,
        "no-such-actor".to_string(),
    ] {
        let err = accept_epic_proposal(&mut f.conn, &actor, &f.epic_id).unwrap_err();
        assert!(format!("{err:#}").contains("authority refused"), "{err:#}");
        let err = send_back_epic_proposal(&mut f.conn, &actor, &f.epic_id, "why").unwrap_err();
        assert!(format!("{err:#}").contains("authority refused"), "{err:#}");
    }
    assert!(live_grant(&f.conn, &f.epic_id).unwrap().is_none());
    assert_eq!(
        get_epic(&f.conn, &f.epic_id).unwrap().unwrap().state,
        "shaping"
    );
}

#[test]
fn send_back_requires_a_note_and_returns_the_epic_to_shaping() {
    let mut f = fixture();
    let err = send_back_epic_proposal(&mut f.conn, &f.human, &f.epic_id, "   ").unwrap_err();
    assert!(format!("{err:#}").contains("needs a note"));
    assert!(epic_proposal(&f.conn, &f.epic_id).unwrap().is_some());

    send_back_epic_proposal(&mut f.conn, &f.human, &f.epic_id, "Split the second Story.").unwrap();
    assert!(epic_proposal(&f.conn, &f.epic_id).unwrap().is_none());
    assert_eq!(
        get_epic(&f.conn, &f.epic_id).unwrap().unwrap().state,
        "shaping"
    );
    let note: String = f
        .conn
        .query_row(
            "SELECT proposal_note FROM epics WHERE id = ?1",
            params![f.epic_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(note, "Split the second Story.");
    assert!(live_grant(&f.conn, &f.epic_id).unwrap().is_none());
    // A decided Proposal cannot be decided again.
    assert!(accept_epic_proposal(&mut f.conn, &f.human, &f.epic_id).is_err());
}

#[test]
fn waves_follow_the_blockers() {
    let order: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
    let mut blockers = BTreeMap::new();
    blockers.insert("b".to_string(), vec!["a".to_string()]);
    blockers.insert("c".to_string(), vec!["b".to_string(), "a".to_string()]);
    let waves = wave_numbers(&order, &blockers);
    assert_eq!(["a", "b", "c", "d"].map(|k| waves[k]), [1, 2, 3, 1],);
    blockers.insert("a".to_string(), vec!["c".to_string()]);
    let waves = wave_numbers(&order, &blockers);
    assert_eq!(
        waves["d"], 1,
        "a cycle neither loops nor moves a free Story"
    );
}

#[test]
fn the_read_model_puts_a_blocked_story_one_wave_after_its_blocker() {
    let mut f = fixture();
    add_blocker(
        &mut f.conn,
        &f.human,
        &f.no_check,
        &Blocker::Story(f.clean.clone()),
    )
    .unwrap();
    let view = epic_proposal(&f.conn, &f.epic_id).unwrap().unwrap();
    let wave_of = |id: &str| view.stories.iter().find(|s| s.id == id).unwrap().wave;
    assert_eq!(wave_of(&f.clean), 1);
    assert_eq!(wave_of(&f.no_check), 2);
    assert_eq!(view.waves.len(), 2);
}

#[test]
fn a_story_the_shape_check_refuses_becomes_an_exception_card_naming_its_reasons() {
    let mut f = fixture();
    flywheel_core::domain::story::update_story(
        &mut f.conn,
        &f.human,
        &f.clean,
        "Clean",
        Some("Starts after #2065 ships."),
    )
    .unwrap();
    let view = epic_proposal(&f.conn, &f.epic_id).unwrap().unwrap();
    let card = view.exceptions.iter().find(|s| s.id == f.clean).unwrap();
    let [ExceptionReason::ShapeCheck { reasons }] = card.reasons.as_slice() else {
        panic!("expected one Shape check reason, got {:?}", card.reasons);
    };
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("#2065"), "{reasons:?}");
    assert_eq!(view.verdict.autopilot, 0);
}
