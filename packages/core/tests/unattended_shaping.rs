//! Issue #2117, ADR 55: Stages 2 and 3 of an Epic run unattended and end in one Epic Proposal.
//!
//! A two-way question is answered with its recommendation and listed as an assumption; a one-way
//! question waits as a Round, and no Epic Proposal exists until the Developer answers it. Every act
//! after the hand-over is Autopilot's or the agent's, never the Developer's.

mod common;

use flywheel_core::domain::acceptance_criterion::unaccept_criterion;
use flywheel_core::domain::actor::local_human_actor_id;
use flywheel_core::domain::authority::{may, Act, Principal, Record, Verdict, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::epic_proposal::{epic_proposal, waiting_epic_proposals};
use flywheel_core::domain::proposal::accept_proposal;
use flywheel_core::domain::round::{answer_round_question, RoundAnswer};
use flywheel_core::domain::session::{
    close_session, start_shaping_session, SessionStatus, ShapingSubject,
};
use flywheel_core::domain::session_kind::SessionKind;
use flywheel_core::domain::shape_check::{
    shape_check, shape_input_for_story, ShapeCheck, ShapeRefusal, Size,
};
use flywheel_core::domain::shaping_tool::{
    apply_shaping_tool_call, ShapingToolCall, ShapingToolOutcome,
};
use flywheel_core::domain::stage::{close_stage, open_stage, StageKind};
use flywheel_core::domain::story_blockers::{add_blocker, remove_blocker, Blocker};
use flywheel_core::domain::story_lane::{record_shaping_lane, RiskLane};
use flywheel_core::domain::unattended_shaping::{
    advance, assumptions_for_epic, begin_session, enter, epics_to_advance, hand_over,
    withdraw_hand_over, Advance,
};
use flywheel_core::domain::{epic, milestone};
use rusqlite::Connection;
use serde_json::{json, Value};

struct Run {
    conn: Connection,
    human: String,
    epic_id: String,
    session_id: String,
    n: u32,
}

/// An Epic whose Stage 1 the Developer closed in Ideation and handed to Autopilot.
fn handed_over() -> Run {
    let (mut conn, human, project) = common::seeded_project();
    let m = milestone::create_milestone(&mut conn, &project.id, &human, "Shaping", None).unwrap();
    let e = epic::create_epic(&mut conn, &human, &m.id, "Unattended Epic").unwrap();
    let ideation = start_shaping_session(
        &mut conn,
        &ShapingSubject::Epic(e.id.clone()),
        SessionKind::Shaping.launch_policy().permission_mode,
        &human,
    )
    .unwrap();
    let stage = open_stage(&conn, &ShapingSubject::Epic(e.id.clone()))
        .unwrap()
        .unwrap();
    close_stage(&mut conn, &human, &stage.id).unwrap();
    close_session(
        &mut conn,
        &ideation.id,
        SessionStatus::Completed,
        None,
        None,
        None,
    )
    .unwrap();
    hand_over(&mut conn, &human, &e.id).unwrap();
    Run {
        conn,
        human,
        epic_id: e.id,
        session_id: String::new(),
        n: 0,
    }
}

impl Run {
    fn start(&mut self) {
        assert_eq!(
            advance(&mut self.conn, &self.epic_id).unwrap(),
            Advance::NeedsSession
        );
        self.session_id = begin_session(&mut self.conn, &self.epic_id).unwrap().id;
    }

    fn call(&mut self, tool: &str, args: Value) -> ShapingToolOutcome {
        self.n += 1;
        let call = ShapingToolCall::parse(tool, &args).unwrap();
        apply_shaping_tool_call(
            &mut self.conn,
            &self.session_id,
            &format!("req-{}", self.n),
            &call,
        )
        .unwrap_or_else(|e| panic!("{tool}: {e:#}"))
    }

    fn finish(&mut self) {
        close_session(
            &mut self.conn,
            &self.session_id,
            SessionStatus::Completed,
            None,
            None,
            None,
        )
        .unwrap();
    }

    fn round(&mut self, questions: &[(&str, bool)]) -> ShapingToolOutcome {
        let questions: Vec<Value> = questions
            .iter()
            .map(|(title, one_way)| {
                json!({
                    "title": title, "question": format!("{title}?"), "grounding": "Read the spec",
                    "recommended_answer": "Yes", "because": "It is the smaller change", "one_way": one_way,
                })
            })
            .collect();
        self.call(
            "round_post",
            json!({ "note": "Settles the slicing.", "questions": questions }),
        )
    }

    fn story(&mut self, title: &str) {
        self.call(
            "propose_story",
            json!({ "title": title, "description": format!("{title}; tested in its own file.") }),
        );
    }

    fn stage_kind(&self) -> StageKind {
        open_stage(&self.conn, &ShapingSubject::Epic(self.epic_id.clone()))
            .unwrap()
            .unwrap()
            .kind
    }

    fn story_keys(&self) -> Vec<String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT key FROM stories WHERE epic_id = ?1 AND state = 'shaping' ORDER BY rank",
            )
            .unwrap();
        stmt.query_map([&self.epic_id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn criteria(&mut self) {
        for key in self.story_keys() {
            self.call(
                "propose_criterion",
                json!({ "story": key, "statement": format!("{key} is tested"), "check": "true" }),
            );
        }
    }

    /// Every actor that wrote an event on the Epic after the hand-over.
    fn actors_after_hand_over(&self) -> Vec<String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT actor_id FROM events WHERE epic_id = ?1 AND sequence >
                 (SELECT sequence FROM events WHERE epic_id = ?1 AND event_type = 'epic.shaping_handed_over')",
            )
            .unwrap();
        stmt.query_map([&self.epic_id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }
}

#[test]
fn an_epic_shaped_unattended_with_two_two_way_questions_ends_in_a_proposal_listing_both_as_assumptions(
) {
    let mut run = handed_over();
    run.start();
    assert_eq!(run.stage_kind(), StageKind::Slice);

    let ShapingToolOutcome::Answered { result, .. } =
        run.round(&[("One Story or two", false), ("Order of the Stories", false)])
    else {
        panic!("a Round of two-way questions is answered at once");
    };
    assert_eq!(
        result["answers"].as_array().map(Vec::len),
        Some(2),
        "{result}"
    );
    run.story("First slice");
    run.story("Second slice");
    run.finish();

    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::NeedsSession,
        "Stage 2 closed, Stage 3 needs its session"
    );
    assert_eq!(run.stage_kind(), StageKind::Criteria);
    run.start();
    run.criteria();
    run.finish();
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Submitted
    );

    let view = epic_proposal(&run.conn, &run.epic_id)
        .unwrap()
        .expect("the Epic Proposal exists");
    assert_eq!(view.verdict.total, 2);
    let titles: Vec<&str> = view.assumptions.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, ["One Story or two", "Order of the Stories"]);
    assert!(view.assumptions.iter().all(|a| a.answer == "Yes"));
    assert_eq!(waiting_epic_proposals(&run.conn).unwrap().len(), 1);

    let actors = run.actors_after_hand_over();
    assert!(
        !actors.contains(&run.human),
        "the Developer decided nothing after the hand-over: {actors:?}"
    );
    assert!(
        actors.contains(&AUTOPILOT_ACTOR_ID.to_string()),
        "{actors:?}"
    );
    let answered_by: Vec<String> = {
        let mut stmt = run
            .conn
            .prepare("SELECT DISTINCT answered_by FROM round_questions WHERE answer IS NOT NULL")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(answered_by, [AUTOPILOT_ACTOR_ID]);
}

#[test]
fn a_one_way_question_stops_at_a_round_and_no_proposal_exists_until_the_developer_answers_it() {
    let mut run = handed_over();
    run.start();
    let ShapingToolOutcome::Held { round_id, .. } = run.round(&[
        ("Name the public endpoint", true),
        ("One Story or two", false),
    ]) else {
        panic!("a Round with a one-way question stays held");
    };
    let assumptions = assumptions_for_epic(&run.conn, &run.epic_id).unwrap();
    assert_eq!(assumptions.len(), 1, "only the two-way question is assumed");
    assert_eq!(assumptions[0].title, "One Story or two");

    run.story("Only slice");
    run.finish();
    match advance(&mut run.conn, &run.epic_id).unwrap() {
        Advance::Waiting(why) => assert!(why.contains("Developer"), "{why}"),
        other => panic!("an open one-way Round holds Shaping: {other:?}"),
    }
    assert!(epic_proposal(&run.conn, &run.epic_id).unwrap().is_none());
    assert_eq!(run.stage_kind(), StageKind::Slice, "the Stage stays open");

    let question_id: String = run
        .conn
        .query_row(
            "SELECT id FROM round_questions WHERE round_id = ?1 AND one_way = 1",
            [&round_id],
            |r| r.get(0),
        )
        .unwrap();
    answer_round_question(
        &mut run.conn,
        &run.human,
        &question_id,
        &RoundAnswer::Recommended,
    )
    .unwrap();

    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::NeedsSession
    );
    run.start();
    run.criteria();
    run.finish();
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Submitted
    );
    assert!(epic_proposal(&run.conn, &run.epic_id).unwrap().is_some());
}

fn criteria_stage_of_a_shaped_run() -> (Run, String) {
    let mut run = handed_over();
    run.start();
    run.story("Only slice");
    run.finish();
    advance(&mut run.conn, &run.epic_id).unwrap();
    assert_eq!(run.stage_kind(), StageKind::Criteria);
    run.start();
    run.criteria();
    run.finish();
    let stage = open_stage(&run.conn, &ShapingSubject::Epic(run.epic_id.clone()))
        .unwrap()
        .unwrap();
    (run, stage.id)
}

#[test]
fn autopilot_never_closes_the_last_stage_even_inside_the_scope() {
    let (mut run, stage_id) = criteria_stage_of_a_shaped_run();
    let epic_id = run.epic_id.clone();
    let mut scope = enter(&mut run.conn, &epic_id).unwrap();
    let err = close_stage(&mut scope, AUTOPILOT_ACTOR_ID, &stage_id).unwrap_err();
    assert!(
        format!("{err:#}").contains("only the Developer closes it"),
        "{err:#}"
    );
    assert_eq!(local_human_actor_id(&scope).unwrap(), run.human);
}

#[test]
fn autopilot_acts_on_no_record_outside_a_scope() {
    let (mut run, stage_id) = criteria_stage_of_a_shaped_run();
    let err = close_stage(&mut run.conn, AUTOPILOT_ACTOR_ID, &stage_id).unwrap_err();
    assert!(
        format!("{err:#}").contains("no unattended Shaping is in progress"),
        "{err:#}"
    );
}

#[test]
fn inside_a_scope_autopilot_acts_only_on_the_scoped_epic() {
    use flywheel_core::domain::epic_proposal::{send_back_epic_proposal, submit_epic_proposal};

    let mut run = handed_over();
    let milestone_id: String = run
        .conn
        .query_row(
            "SELECT milestone_id FROM epics WHERE id = ?1",
            [&run.epic_id],
            |r| r.get(0),
        )
        .unwrap();
    let other = epic::create_epic(&mut run.conn, &run.human, &milestone_id, "Other Epic").unwrap();
    start_shaping_session(
        &mut run.conn,
        &ShapingSubject::Epic(other.id.clone()),
        SessionKind::Shaping.launch_policy().permission_mode,
        &run.human,
    )
    .unwrap();
    let other_stage = open_stage(&run.conn, &ShapingSubject::Epic(other.id.clone()))
        .unwrap()
        .unwrap();

    let other_session = {
        let id: String = run
            .conn
            .query_row(
                "SELECT id FROM sessions WHERE epic_id = ?1",
                [&other.id],
                |r| r.get(0),
            )
            .unwrap();
        id
    };
    let other_proposal = match apply_shaping_tool_call(
        &mut run.conn,
        &other_session,
        "req-p",
        &ShapingToolCall::parse(
            "propose_spec_change",
            &json!({ "field": "scope", "text": "Narrower.", "why": "It reads too wide" }),
        )
        .unwrap(),
    )
    .unwrap()
    {
        ShapingToolOutcome::Answered { result, .. } => {
            result["proposal_id"].as_str().unwrap().to_string()
        }
        other => panic!("{other:?}"),
    };
    let other_round = match apply_shaping_tool_call(
        &mut run.conn,
        &other_session,
        "req-r",
        &ShapingToolCall::parse(
            "round_post",
            &json!({ "note": "n", "questions": [{
                "title": "Q", "question": "Q?", "grounding": "g",
                "recommended_answer": "Yes", "because": "b", "one_way": false }] }),
        )
        .unwrap(),
    )
    .unwrap()
    {
        ShapingToolOutcome::Held { round_id, .. } => round_id,
        other => panic!("{other:?}"),
    };
    let own_criterion: String = {
        run.start();
        run.story("Own slice");
        run.finish();
        advance(&mut run.conn, &run.epic_id).unwrap();
        run.start();
        run.criteria();
        run.finish();
        run.conn
            .query_row(
                "SELECT c.id FROM acceptance_criteria c JOIN stories s ON s.id = c.story_id WHERE s.epic_id = ?1",
                [&run.epic_id],
                |r| r.get(0),
            )
            .unwrap()
    };

    let own_story: String = run
        .conn
        .query_row(
            "SELECT id FROM stories WHERE epic_id = ?1",
            [&run.epic_id],
            |r| r.get(0),
        )
        .unwrap();

    let epic_id = run.epic_id.clone();
    let mut scope = enter(&mut run.conn, &epic_id).unwrap();
    let blocker = Blocker::Epic(other.id.clone());
    add_blocker(&mut scope, AUTOPILOT_ACTOR_ID, &own_story, &blocker)
        .expect("a Story's blockers on the scoped Epic are the hand-over's");
    remove_blocker(&mut scope, AUTOPILOT_ACTOR_ID, &own_story, &blocker).unwrap();
    for record in [
        Record::Proposal(&other_proposal),
        Record::Round(&other_round),
        Record::None,
    ] {
        let verdict = may(&scope, &Principal::Autopilot, Act::Shape, record);
        assert!(matches!(verdict, Verdict::Refused(_)), "{record:?}");
    }
    refused_text(accept_proposal(&mut scope, AUTOPILOT_ACTOR_ID, &other_proposal).unwrap_err());
    refused_text(unaccept_criterion(&mut scope, AUTOPILOT_ACTOR_ID, &own_criterion).unwrap_err());
    let refused = |e: anyhow::Error| {
        let text = format!("{e:#}");
        assert!(text.contains("authority refused"), "{text}");
    };
    refused(close_stage(&mut scope, AUTOPILOT_ACTOR_ID, &other_stage.id).unwrap_err());
    refused(submit_epic_proposal(&mut scope, AUTOPILOT_ACTOR_ID, &other.id).unwrap_err());
    refused(hand_over(&mut scope, AUTOPILOT_ACTOR_ID, &epic_id).unwrap_err());
    refused(withdraw_hand_over(&mut scope, AUTOPILOT_ACTOR_ID, &epic_id).unwrap_err());
    refused(send_back_epic_proposal(&mut scope, AUTOPILOT_ACTOR_ID, &epic_id, "No.").unwrap_err());
    drop(scope);

    assert!(
        flywheel_core::domain::unattended_shaping::is_handed_over(&run.conn, &epic_id).unwrap()
    );
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Submitted,
        "the scoped Epic's own acts still pass"
    );
}

fn refused_text(e: anyhow::Error) {
    let text = format!("{e:#}");
    assert!(text.contains("authority refused"), "{text}");
}

#[test]
fn a_session_of_a_handed_over_epic_reads_the_unattended_rules_and_a_send_back_note() {
    use flywheel_core::domain::epic_proposal::send_back_epic_proposal;
    use flywheel_core::shaping_packet::build_epic_shaping_packet;

    let mut run = handed_over();
    run.start();
    run.story("Only slice");
    run.finish();
    advance(&mut run.conn, &run.epic_id).unwrap();
    run.start();
    run.criteria();
    run.finish();
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Submitted
    );

    send_back_epic_proposal(&mut run.conn, &run.human, &run.epic_id, "Split the slice.").unwrap();
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::NeedsSession,
        "a note needs a session that reads it"
    );
    let packet = build_epic_shaping_packet(&run.conn, &run.epic_id).unwrap();
    assert!(packet.contains("Mark it `one_way: true`"), "{packet}");
    assert!(packet.contains("Split the slice."), "{packet}");
}

#[test]
fn an_epic_not_handed_over_is_untouched_by_the_tick_and_refuses_autopilot() {
    let (mut conn, human, project) = common::seeded_project();
    let m = milestone::create_milestone(&mut conn, &project.id, &human, "Shaping", None).unwrap();
    let e = epic::create_epic(&mut conn, &human, &m.id, "Attended Epic").unwrap();
    assert!(matches!(
        advance(&mut conn, &e.id).unwrap(),
        Advance::Waiting(_)
    ));
    assert!(begin_session(&mut conn, &e.id).is_err());
    assert!(
        hand_over(&mut conn, &human, &e.id).is_err(),
        "Stage 1 is Ideation's"
    );
    assert!(
        hand_over(&mut conn, AUTOPILOT_ACTOR_ID, &e.id).is_err(),
        "only the Developer hands over"
    );
}

#[test]
fn a_withdrawn_hand_over_starts_no_session_and_only_the_developer_withdraws_it() {
    let mut run = handed_over();
    assert!(
        withdraw_hand_over(&mut run.conn, AUTOPILOT_ACTOR_ID, &run.epic_id).is_err(),
        "only the Developer withdraws"
    );
    assert_eq!(
        epics_to_advance(&run.conn).unwrap(),
        vec![run.epic_id.clone()]
    );

    withdraw_hand_over(&mut run.conn, &run.human, &run.epic_id).unwrap();

    assert!(epics_to_advance(&run.conn).unwrap().is_empty());
    assert!(matches!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Waiting(_)
    ));
    assert!(begin_session(&mut run.conn, &run.epic_id).is_err());
    let events: i64 = run
        .conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE event_type = 'epic.shaping_hand_over_withdrawn'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(events, 1);
    assert!(
        withdraw_hand_over(&mut run.conn, &run.human, &run.epic_id).is_err(),
        "nothing left to withdraw"
    );
}

#[test]
fn a_size_filed_with_a_story_is_stored_and_an_l_story_fails_the_shape_check() {
    let mut run = handed_over();
    run.start();
    run.call(
        "propose_story",
        json!({ "title": "Big slice", "description": "Does all of it; tested in all.", "size": "L" }),
    );
    run.call(
        "propose_story",
        json!({ "title": "Small slice", "description": "Does a part; tested in part.", "size": "S" }),
    );
    let stored: Vec<(String, String, Option<String>)> = {
        let mut stmt = run
            .conn
            .prepare("SELECT id, title, size FROM stories WHERE epic_id = ?1 ORDER BY rank")
            .unwrap();
        stmt.query_map([&run.epic_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let sizes: Vec<(&str, Option<&str>)> = stored
        .iter()
        .map(|(_, title, size)| (title.as_str(), size.as_deref()))
        .collect();
    assert_eq!(
        sizes,
        [("Big slice", Some("L")), ("Small slice", Some("S"))]
    );

    let input = shape_input_for_story(&run.conn, &stored[0].0).unwrap();
    assert_eq!(input.size, Some(Size::L));
    match shape_check(&input) {
        ShapeCheck::Refused(reasons) => {
            assert!(reasons.iter().any(|r| matches!(r, ShapeRefusal::SizeL)))
        }
        ShapeCheck::Pass => panic!("an L Story is refused until it is split"),
    }
    let small = shape_input_for_story(&run.conn, &stored[1].0).unwrap();
    assert_eq!(small.size, Some(Size::S));
}

#[test]
fn a_size_that_is_not_s_m_or_l_is_refused() {
    let args = json!({ "title": "A slice", "description": "Does a part.", "size": "XL" });
    let err = ShapingToolCall::parse("propose_story", &args).unwrap_err();
    assert!(format!("{err:#}").contains("`size`"), "{err:#}");
}

#[test]
fn the_epic_proposal_shows_each_storys_size_and_stored_lane() {
    let mut run = handed_over();
    run.start();
    run.call(
        "propose_story",
        json!({ "title": "Sized slice", "description": "Does a part; tested in part.", "size": "M" }),
    );
    run.finish();
    advance(&mut run.conn, &run.epic_id).unwrap();
    run.start();
    run.criteria();
    run.finish();
    let story_id: String = run
        .conn
        .query_row(
            "SELECT id FROM stories WHERE epic_id = ?1",
            [&run.epic_id],
            |r| r.get(0),
        )
        .unwrap();
    record_shaping_lane(&mut run.conn, &story_id, RiskLane::Wide, "names infra/").unwrap();
    assert_eq!(
        advance(&mut run.conn, &run.epic_id).unwrap(),
        Advance::Submitted
    );

    let view = epic_proposal(&run.conn, &run.epic_id).unwrap().unwrap();
    let story = &view.stories[0];
    assert_eq!(story.size.as_deref(), Some("M"));
    let lane = story.lane.as_ref().expect("the stored lane is shown");
    assert_eq!(
        (lane.lane.as_str(), lane.source.as_str()),
        ("wide", "shaping")
    );
}
