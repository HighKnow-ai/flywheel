//! Authority (ADR 46): who may take which act, for the Developer and for Autopilot under a grant.

mod common;

use flywheel_core::domain::acceptance_criterion::{accept_criterion, create_criterion};
use flywheel_core::domain::actor::system_actor;
use flywheel_core::domain::authority::{
    grant_epic, live_grant, may, withdraw_grant, Act, Principal, Record, Verdict,
    AUTOPILOT_ACTOR_ID,
};
use flywheel_core::domain::check::{record_check_run, set_check, CheckResult, CheckRunRecord};
use flywheel_core::domain::story::{set_story_state, StoryState};
use rusqlite::Connection;

struct Fixture {
    conn: Connection,
    human: String,
    epic_id: String,
    story_id: String,
    criterion_id: String,
}

/// A Ready Story with one criterion and one Check, in an Epic that holds no grant yet.
fn fixture() -> Fixture {
    let (mut conn, human, project) = common::seeded_project();
    let story = common::new_story(&mut conn, &project.id, &human, "A Story");
    let criterion = create_criterion(&mut conn, &human, &story.id, "It works.").unwrap();
    set_check(&mut conn, &human, &criterion.id, "true", None).unwrap();
    set_story_state(&mut conn, &human, &story.id, StoryState::Ready).unwrap();
    Fixture {
        conn,
        human,
        epic_id: story.epic_id,
        story_id: story.id,
        criterion_id: criterion.id,
    }
}

fn run_check(f: &mut Fixture, result: CheckResult) {
    let check = flywheel_core::domain::check::check_for_criterion(&f.conn, &f.criterion_id)
        .unwrap()
        .unwrap();
    let at = flywheel_core::timestamp::now_rfc3339();
    record_check_run(
        &mut f.conn,
        &check.id,
        &CheckRunRecord {
            commit_sha: "abc123",
            result,
            exit_code: Some(0),
            output_tail: None,
            started_at: &at,
            ended_at: &at,
        },
    )
    .unwrap();
}

fn verdict(f: &Fixture, principal: &Principal, act: Act) -> Verdict {
    let record = match act {
        Act::AcceptCriterion => Record::Criterion(&f.criterion_id),
        Act::Grant => Record::Epic(&f.epic_id),
        _ => Record::Story(&f.story_id),
    };
    may(&f.conn, principal, act, record)
}

fn is_allowed(v: &Verdict) -> bool {
    matches!(v, Verdict::Allowed { .. })
}

fn autopilot_principal(f: &Fixture) -> Principal {
    Principal::of(&f.conn, AUTOPILOT_ACTOR_ID).unwrap()
}

#[test]
fn every_act_is_allowed_or_refused_for_each_principal_as_the_table_says() {
    let mut f = fixture();
    run_check(&mut f, CheckResult::Passed);
    let developer = Principal::of(&f.conn, &f.human).unwrap();
    assert_eq!(developer, Principal::Developer);
    let autopilot = autopilot_principal(&f);
    assert_eq!(autopilot, Principal::Autopilot);

    // Autopilot with no grant: every act is refused.
    for act in Act::ALL {
        assert!(
            is_allowed(&verdict(&f, &developer, act)),
            "the Developer may {act:?}"
        );
        assert!(
            !is_allowed(&verdict(&f, &autopilot, act)),
            "Autopilot with no grant may not {act:?}"
        );
    }

    grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    let covered = [
        Act::Start,
        Act::Resume,
        Act::AcceptCriterion,
        Act::TakeCorrection,
        Act::Merge,
    ];
    for act in Act::ALL {
        let v = verdict(&f, &autopilot, act);
        assert_eq!(
            is_allowed(&v),
            covered.contains(&act),
            "Autopilot with a grant, {act:?}: {v:?}"
        );
    }
}

#[test]
fn a_grant_never_merges_a_prepare_only_story() {
    let f = fixture();
    let mut f = f;
    grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    let autopilot = autopilot_principal(&f);
    assert!(is_allowed(&verdict(&f, &autopilot, Act::Merge)));
    f.conn
        .execute(
            "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
            [&f.story_id],
        )
        .unwrap();
    let v = verdict(&f, &autopilot, Act::Merge);
    assert!(
        matches!(&v, Verdict::Refused(r) if r.0.contains("prepare-only")),
        "{v:?}"
    );
    let developer = Principal::of(&f.conn, &f.human).unwrap();
    assert!(is_allowed(&verdict(&f, &developer, Act::Merge)));
}

#[test]
fn autopilot_accepts_a_criterion_only_on_a_passing_check_in_the_run_of_record() {
    let mut f = fixture();
    grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    let autopilot = autopilot_principal(&f);
    assert!(!is_allowed(&verdict(&f, &autopilot, Act::AcceptCriterion)));
    run_check(&mut f, CheckResult::Failed);
    assert!(!is_allowed(&verdict(&f, &autopilot, Act::AcceptCriterion)));
    accept_criterion(&mut f.conn, AUTOPILOT_ACTOR_ID, &f.criterion_id).unwrap_err();
    run_check(&mut f, CheckResult::Passed);
    accept_criterion(&mut f.conn, AUTOPILOT_ACTOR_ID, &f.criterion_id).unwrap();
}

#[test]
fn a_withdrawn_grant_refuses_the_next_start() {
    let mut f = fixture();
    let grant = grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    withdraw_grant(&mut f.conn, &f.human, &f.epic_id).unwrap();
    assert!(live_grant(&f.conn, &f.epic_id).unwrap().is_none());
    let err = set_story_state(
        &mut f.conn,
        AUTOPILOT_ACTOR_ID,
        &f.story_id,
        StoryState::Running,
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("no live grant"), "{err:#}");
    let state: String = f
        .conn
        .query_row(
            "SELECT state FROM stories WHERE id = ?1",
            [&f.story_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "ready");

    let again = grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    assert_ne!(again.id, grant.id, "a new acceptance writes a new grant");
    set_story_state(
        &mut f.conn,
        AUTOPILOT_ACTOR_ID,
        &f.story_id,
        StoryState::Running,
    )
    .unwrap();
}

#[test]
fn every_autopilot_act_records_its_grant_in_the_event_log() {
    let mut f = fixture();
    let grant = grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    set_story_state(
        &mut f.conn,
        AUTOPILOT_ACTOR_ID,
        &f.story_id,
        StoryState::Running,
    )
    .unwrap();
    let payloads: Vec<String> = {
        let mut stmt = f
            .conn
            .prepare("SELECT payload FROM events WHERE actor_id = ?1")
            .unwrap();
        stmt.query_map([AUTOPILOT_ACTOR_ID], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert!(!payloads.is_empty(), "the start wrote an event");
    for payload in payloads {
        let json: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(json["grant_id"], grant.id.as_str(), "{payload}");
    }
    let developer_events: i64 = f
        .conn
        .query_row(
            "SELECT count(*) FROM events WHERE actor_id = ?1 AND payload LIKE '%grant_id%'
             AND event_type NOT LIKE 'epic.autopilot_%'",
            [&f.human],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        developer_events, 0,
        "the Developer's own acts carry no grant id"
    );
}

#[test]
fn autopilot_is_its_own_actor_and_never_the_developer_or_the_flywheel_system_actor() {
    let f = fixture();
    assert_ne!(AUTOPILOT_ACTOR_ID, f.human);
    assert_ne!(AUTOPILOT_ACTOR_ID, system_actor(&f.conn).unwrap().id);
}

#[test]
fn only_the_developer_writes_or_withdraws_a_grant() {
    let mut f = fixture();
    assert!(grant_epic(&mut f.conn, AUTOPILOT_ACTOR_ID, &f.epic_id).is_err());
    grant_epic(&mut f.conn, &f.human, &f.epic_id).unwrap();
    assert!(withdraw_grant(&mut f.conn, AUTOPILOT_ACTOR_ID, &f.epic_id).is_err());
    assert!(live_grant(&f.conn, &f.epic_id).unwrap().is_some());
}

#[test]
fn a_bare_state_write_cannot_reach_a_state_that_has_its_own_command() {
    use flywheel_core::domain::authority::bare_move_refusal;
    for (to, command) in [
        (StoryState::Dropped, "story_drop"),
        (StoryState::Merged, "story_merge"),
        (StoryState::Ready, "story_make_ready"),
        (StoryState::Running, "story_start"),
    ] {
        let refusal = bare_move_refusal(to).expect("a command of its own");
        assert!(refusal.contains(command), "{refusal}");
    }
    assert!(bare_move_refusal(StoryState::InReview).is_none());
}
