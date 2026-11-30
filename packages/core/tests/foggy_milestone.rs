//! Decision #2102, Autopilot story 5 (#2117): a foggy idea becomes a Milestone in Shaping and its
//! research questions run as Quick Stories. Ideation files the idea as a `create_milestone` Roadmap
//! change with `research_questions`; the Developer's acceptance writes the Milestone and the Stories.

mod common;

use common::with_scratch_worktree_root;
use flywheel_core::domain::acceptance_criterion::criteria_for_story;
use flywheel_core::domain::foggy_milestone::{
    research_answered, research_findings, RESEARCH_EPIC_TITLE,
};
use flywheel_core::domain::milestone::{get_milestone, roadmap};
use flywheel_core::domain::proposal::accept_proposal_released;
use flywheel_core::domain::quick_story::DEFAULT_CRITERION;
use flywheel_core::domain::session::{start_session, start_shaping_session, ShapingSubject};
use flywheel_core::domain::session_kind::SessionKind;
use flywheel_core::domain::session_summary::create_summary;
use flywheel_core::domain::shaping_tool::{
    apply_shaping_tool_call, ShapingToolCall, ShapingToolOutcome,
};
use flywheel_core::domain::story::{set_story_state, stories_in_epic, StoryState};
use flywheel_core::shaping_packet::build_milestone_shaping_packet;
use rusqlite::Connection;
use serde_json::{json, Value};

fn file_foggy_idea(
    conn: &mut Connection,
    human: &str,
    project_id: &str,
    args: Value,
) -> anyhow::Result<String> {
    let session = start_shaping_session(
        conn,
        &ShapingSubject::Roadmap(project_id.to_string()),
        SessionKind::Shaping.launch_policy().permission_mode,
        human,
    )?
    .id;
    let call = ShapingToolCall::parse("propose_roadmap_change", &args)?;
    match apply_shaping_tool_call(conn, &session, "req-1", &call)? {
        ShapingToolOutcome::Answered { result, .. } => {
            Ok(result["proposal_id"].as_str().unwrap().to_string())
        }
        other => panic!("a Proposal is answered at once: {other:?}"),
    }
}

fn foggy_args(questions: Value) -> Value {
    json!({
        "change": "create_milestone",
        "title": "Offline mode",
        "exit_test": "A developer works a day with no network",
        "research_questions": questions,
        "why": "Too foggy for an Epic",
    })
}

#[test]
fn a_foggy_idea_becomes_a_milestone_in_shaping_with_its_research_questions_as_quick_stories() {
    let (mut conn, human, project) = common::seeded_project();
    let before = roadmap(&conn, &project.id).unwrap().len();
    let p = file_foggy_idea(
        &mut conn,
        &human,
        &project.id,
        foggy_args(json!([
            "Which stores can work offline?",
            "What does sync cost per day?"
        ])),
    )
    .unwrap();

    assert_eq!(
        roadmap(&conn, &project.id).unwrap().len(),
        before,
        "the agent's Proposal writes no Milestone and no Story"
    );

    accept_proposal_released(&mut conn, &human, &p, None).unwrap();
    let milestone = roadmap(&conn, &project.id).unwrap().pop().unwrap();
    assert_eq!(
        (milestone.title.as_str(), milestone.state.as_str()),
        ("Offline mode", "shaping")
    );
    let findings = research_findings(&conn, &milestone.id).unwrap();
    assert_eq!(
        findings
            .iter()
            .map(|f| f.question.as_str())
            .collect::<Vec<_>>(),
        [
            "Which stores can work offline?",
            "What does sync cost per day?"
        ]
    );
    for f in &findings {
        assert_eq!(f.state, "ready", "a Quick Story is ready to start");
        assert_eq!(f.answer, None);
        let criteria = criteria_for_story(&conn, &f.story_id).unwrap();
        assert_eq!(criteria.len(), 1);
        assert_eq!(criteria[0].statement, DEFAULT_CRITERION);
    }
    let epic_title: String = conn
        .query_row(
            "SELECT e.title FROM epics e JOIN stories s ON s.epic_id = e.id WHERE s.id = ?1",
            [&findings[0].story_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(epic_title, RESEARCH_EPIC_TITLE);
    let rows = flywheel_core::query::progress::epic_progress(&conn, &milestone.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].research, "the roster marks the research Epic");
    assert!(!research_answered(&conn, &milestone.id).unwrap());
    let actor_of_story: String = conn
        .query_row(
            "SELECT created_by FROM stories WHERE id = ?1",
            [&findings[0].story_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        actor_of_story, human,
        "the Developer's acceptance wrote them"
    );
}

#[test]
fn a_clear_milestone_has_no_research_questions() {
    let (mut conn, human, project) = common::seeded_project();
    let p = file_foggy_idea(&mut conn, &human, &project.id, foggy_args(json!([]))).unwrap();
    accept_proposal_released(&mut conn, &human, &p, None).unwrap();
    let m = roadmap(&conn, &project.id).unwrap().pop().unwrap();
    assert!(research_findings(&conn, &m.id).unwrap().is_empty());
    assert!(!research_answered(&conn, &m.id).unwrap());
}

#[test]
fn research_questions_are_bounded_and_refused_when_blank() {
    let (mut conn, human, project) = common::seeded_project();
    let too_many: Vec<String> = (0..13).map(|i| format!("Question {i}?")).collect();
    assert!(file_foggy_idea(&mut conn, &human, &project.id, foggy_args(json!(too_many))).is_err());
    assert!(file_foggy_idea(&mut conn, &human, &project.id, foggy_args(json!(["  "]))).is_err());
}

#[test]
fn finishing_the_research_makes_its_answers_available_to_shaping_and_the_milestone_stays_in_shaping(
) {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = common::seeded_git_project();
        let p = file_foggy_idea(
            &mut conn,
            &human,
            &project.id,
            foggy_args(json!([
                "Which stores can work offline?",
                "What does sync cost per day?"
            ])),
        )
        .unwrap();
        accept_proposal_released(&mut conn, &human, &p, None).unwrap();
        let m = roadmap(&conn, &project.id).unwrap().pop().unwrap();
        let findings = research_findings(&conn, &m.id).unwrap();

        let packet = build_milestone_shaping_packet(&conn, &m.id).unwrap();
        assert!(packet.contains("Research questions"), "{packet}");
        assert!(
            packet.contains("Which stores can work offline?"),
            "{packet}"
        );
        assert!(packet.contains("no answer yet"), "{packet}");

        // The first question is worked and handed off; the second is still open.
        let first = &findings[0].story_id;
        set_story_state(&mut conn, &human, first, StoryState::Running).unwrap();
        let run = start_session(&mut conn, first, "acceptEdits", &human).unwrap();
        create_summary(
            &mut conn,
            &run.id,
            "Only the settings store can.",
            "Keep sync out of scope.",
        )
        .unwrap();
        set_story_state(&mut conn, &human, first, StoryState::InReview).unwrap();

        let after = research_findings(&conn, &m.id).unwrap();
        assert_eq!(
            after[0].answer.as_deref(),
            Some("Only the settings store can.\n\nDecisions: Keep sync out of scope.")
        );
        assert_eq!(after[1].answer, None);
        assert!(
            !research_answered(&conn, &m.id).unwrap(),
            "one question is still open"
        );

        let packet = build_milestone_shaping_packet(&conn, &m.id).unwrap();
        assert!(packet.contains("Only the settings store can."), "{packet}");
        assert!(packet.contains("no answer yet"), "{packet}");

        let second = &findings[1].story_id;
        set_story_state(&mut conn, &human, second, StoryState::Running).unwrap();
        let run = start_session(&mut conn, second, "acceptEdits", &human).unwrap();
        create_summary(&mut conn, &run.id, "About 40 MB.", "").unwrap();
        set_story_state(&mut conn, &human, second, StoryState::InReview).unwrap();
        assert!(research_answered(&conn, &m.id).unwrap());
        let packet = build_milestone_shaping_packet(&conn, &m.id).unwrap();
        assert!(packet.contains("About 40 MB."), "{packet}");
        assert!(!packet.contains("no answer yet"), "{packet}");

        let m = get_milestone(&conn, &m.id).unwrap().unwrap();
        assert_eq!(
            m.state, "shaping",
            "only the Developer's closing of its Stage moves it"
        );
        let epic_id: String = conn
            .query_row("SELECT epic_id FROM stories WHERE id = ?1", [first], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stories_in_epic(&conn, &epic_id).unwrap().len(), 2);
    });
}
