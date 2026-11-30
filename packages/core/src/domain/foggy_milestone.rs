//! A foggy idea (decision #2102, docs/mvp-spec.md §13): an idea that cannot be shaped into an Epic yet
//! becomes a Milestone in Shaping. Its exit test is the destination, and each research question is a
//! Quick Story ([`crate::domain::quick_story`]) in the Epic [`RESEARCH_EPIC_TITLE`] of that Milestone.
//!
//! Ideation hands the idea over as a `create_milestone` Roadmap change with `research_questions`. The
//! Developer accepts it, and that acceptance is the act that writes the Milestone and its Stories, so
//! nothing here is attributed to the Developer on its own. A Story is answered once it is handed off:
//! its latest Session summary is the answer ([`research_findings`]), and the Milestone's shaping packet
//! carries every answer back to Shaping. The Milestone leaves Shaping as any Milestone does, when the
//! Developer closes its Stage; Epics the map produces are filed in the same Milestone.

use anyhow::Context;
use rusqlite::{params, Connection, Transaction};

use crate::domain::epic::{create_epic_in_tx, EpicSpec};
use crate::domain::quick_story::{title_for, DEFAULT_CRITERION};
use crate::domain::session_summary::list_summaries_for_story;
use crate::domain::story::{write_story_by_hand_in_tx, HandWrittenCriterion};

/// The title of the Epic that holds a foggy Milestone's research questions.
pub const RESEARCH_EPIC_TITLE: &str = "Research questions";

/// The most research questions one foggy idea carries: the size of a Round.
pub const MAX_RESEARCH_QUESTIONS: usize = 12;

/// The longest research question, in characters.
pub const MAX_RESEARCH_QUESTION_LEN: usize = 1000;

/// One research question and what is known of its answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ResearchFinding {
    pub story_id: String,
    pub key: String,
    pub question: String,
    pub state: String,
    /// The hand-off's text, once the Story is handed off (In review, Landing or Merged); `None` while
    /// it is still being worked or when the session left only a stub.
    pub answer: Option<String>,
}

/// Check a list of research questions: at most [`MAX_RESEARCH_QUESTIONS`], each a non-blank text of at
/// most [`MAX_RESEARCH_QUESTION_LEN`] characters. Returns them trimmed.
pub fn clean_research_questions(questions: &[String]) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(
        questions.len() <= MAX_RESEARCH_QUESTIONS,
        "a foggy idea has at most {MAX_RESEARCH_QUESTIONS} research questions, and this one has {}",
        questions.len()
    );
    questions
        .iter()
        .map(|q| {
            let q = q.trim();
            anyhow::ensure!(!q.is_empty(), "a research question needs words");
            anyhow::ensure!(
                q.chars().count() <= MAX_RESEARCH_QUESTION_LEN,
                "a research question is at most {MAX_RESEARCH_QUESTION_LEN} characters"
            );
            Ok(q.to_string())
        })
        .collect()
}

/// Write the research Epic of `milestone_id` and one Ready Quick Story for each question, as
/// `actor_id`. Writes nothing when there is no question. Developer-only, as every Story writer is.
pub(crate) fn write_research_questions_in_tx(
    tx: &Transaction,
    actor_id: &str,
    milestone_id: &str,
    questions: &[String],
) -> anyhow::Result<Vec<String>> {
    if questions.is_empty() {
        return Ok(Vec::new());
    }
    let epic = create_epic_in_tx(
        tx,
        actor_id,
        milestone_id,
        RESEARCH_EPIC_TITLE,
        &EpicSpec::default(),
        serde_json::json!({ "label": "Opened the research questions of a foggy idea" }),
    )?;
    questions
        .iter()
        .map(|question| {
            Ok(write_story_by_hand_in_tx(
                tx,
                actor_id,
                &epic.id,
                &title_for(question),
                Some(question),
                &[HandWrittenCriterion {
                    statement: DEFAULT_CRITERION,
                    check_command: None,
                }],
            )
            .context("failed to write a research question")?
            .id)
        })
        .collect()
}

/// The research questions of `milestone_id` in Epic order, each with its answer when it has one. A
/// Dropped question is left out: it was given up.
pub fn research_findings(
    conn: &Connection,
    milestone_id: &str,
) -> anyhow::Result<Vec<ResearchFinding>> {
    let mut stmt = conn.prepare(
        "SELECT s.id, s.key, COALESCE(s.description, s.title), s.state FROM stories s \
         JOIN epics e ON e.id = s.epic_id \
         WHERE e.milestone_id = ?1 AND e.title = ?2 AND s.state != 'dropped' \
         ORDER BY e.rank, s.rank, s.id",
    )?;
    let rows = stmt
        .query_map(params![milestone_id, RESEARCH_EPIC_TITLE], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<(String, String, String, String)>, _>>()
        .context("failed to read the Milestone's research questions")?;
    rows.into_iter()
        .map(|(story_id, key, question, state)| {
            let handed_off = matches!(state.as_str(), "in_review" | "landing" | "merged");
            let answer = if handed_off {
                list_summaries_for_story(conn, &story_id)?
                    .into_iter()
                    .rev()
                    .find(|s| !s.is_stub)
                    .map(|s| answer_text(&s.next_session_must_know, &s.decisions))
            } else {
                None
            };
            Ok(ResearchFinding {
                story_id,
                key,
                question,
                state,
                answer,
            })
        })
        .collect()
}

fn answer_text(must_know: &str, decisions: &str) -> String {
    match (must_know.trim(), decisions.trim()) {
        (a, "") => a.to_string(),
        ("", d) => d.to_string(),
        (a, d) => format!("{a}\n\nDecisions: {d}"),
    }
}

/// Whether the Milestone has research questions and every one of them is answered.
pub fn research_answered(conn: &Connection, milestone_id: &str) -> anyhow::Result<bool> {
    let findings = research_findings(conn, milestone_id)?;
    Ok(!findings.is_empty() && findings.iter().all(|f| f.answer.is_some()))
}
