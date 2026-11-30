//! The shaping packet (docs/mvp-spec.md §3, issue #122): everything a shaping session on an Epic
//! starts from, read off the board and the project's checkout. It is the shaping sibling of the
//! Context packet (`context_packet.rs`) and shares its helpers: a shaping session is rebuilt from
//! the record it shapes, so ending one loses nothing.
//!
//! Seven sections in a fixed order, stable parts first so prompt caching works: the standing shaping
//! instructions; the Milestone line and the Epic spec in full, with the Proposals rejected on it;
//! the ADR index and the glossary path; the sibling Epics; the Epic's Stories in execution order
//! with their pending Story Proposals (issue #127); the Rounds so far, each with its answers
//! (issue #124: a killed session's successor picks up at the open Round); the closing instruction,
//! which says to wait on the open Round with `round_wait`, or to post the next Round.
//!
//! Issue #132: [`build_milestone_shaping_packet`] is the Milestone's variant, for its one Stage, Exit
//! test: the standing instructions for challenging an exit test; the Roadmap, every Milestone in order
//! with its state and exit test; the Epics under this Milestone, each with its state and exit test;
//! the ADR index and the glossary path; the Rounds so far; the closing instruction. It reads no Story
//! detail and no diff.
//!
//! Deterministic by construction: the same board state and the same checkout give a byte-identical
//! packet. Every list is read in a fixed order (rank then id, file name, creation time then id) and
//! nothing reads the clock.
//!
//! A shaping session has no worktree (ADR 0002: repo knowledge reaches the repo only through a
//! Story's worktree), so the ADRs and the glossary are read from the project's own checkout.
//!
//! The standing instructions adapt the `grilling` skill of mattpocock/skills
//! (https://github.com/mattpocock/skills, MIT, Copyright (c) 2026 Matt Pocock). Its licence ships
//! as `LICENSES/mattpocock-skills.txt`, named in `NOTICE` (docs/mvp-spec.md §11).

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Context;
use rusqlite::{params, Connection};

use crate::context_packet::{live_adrs, non_blank, rejected_proposals, section};
use crate::domain::acceptance_criterion::criteria_for_story;
use crate::domain::adr_link::{adr_links_for_project, AdrLinkTarget};
use crate::domain::check::check_for_criterion;
use crate::domain::epic::get_epic;
use crate::domain::foggy_milestone::research_findings;
use crate::domain::milestone::{get_milestone, milestone_state, roadmap, MilestoneState};
use crate::domain::proposal::proposals_on_epic;
use crate::domain::proposal_apply::{NewCriterion, NewStory, RunsAfter};
use crate::domain::round::{rounds_for_epic, rounds_for_milestone, Round};
use crate::domain::session::ShapingSubject;
use crate::domain::stage::{open_stage, StageKind};
use crate::domain::story::stories_in_epic;

/// The standing shaping instructions: the grilling prompt of mattpocock/skills, adapted to Rounds
/// on a Flywheel board, read-only sessions and the Epic's three Stages.
const STANDING_INSTRUCTIONS: &str = "\
You are shaping one Epic on a Flywheel board with the developer. This packet is everything you start \
from: it is rebuilt from the board for every session, so nothing from an earlier session's \
conversation reaches you except what is written here.

Shaping is read-only. You may read the repository (Read, Glob, Grep) and you change nothing in it. \
Anything that would change the board, an ADR or the glossary is a Proposal, which does nothing until \
the developer accepts it. Shaping never produces Tasks.

Grill the developer about this Epic until you reach a shared understanding. Map it as a design tree: \
every decision branches into the decisions that hang off it.

Work the tree in Rounds. The frontier is every decision whose prerequisites are already settled: the \
questions you can ask now without guessing at answers you have not heard yet. Ask the whole frontier \
in one Round, then wait for the developer's answers before the next Round. A Round is a one-paragraph \
note on what it settles, then the numbered questions. Each question carries a short title, a grounding \
line (what you read that raised it), your recommended answer and a one-line reason for it. Word each \
question so \"yes\" accepts your recommended answer.

Post each Round with the `round_post` tool. The developer answers it on the board, question by \
question, accepting your recommendation or writing their own, and every answer is saved as it is \
given. The call waits until the developer has answered every question, however long that takes, then \
answers with every answer in order. Never ask a Round's questions in your reply: a question asked \
there reaches nobody.

Each Round the developer answers reshapes the tree: settled decisions push the frontier outward and \
unblock the questions that hung on them. Recompute the frontier and ask the next Round. A question \
whose answer depends on another question still open in this Round belongs to a later Round.

Finding facts is your job, never the developer's. When a question needs a fact from the code, the \
ADRs in `docs/adr/` or the glossary, read it yourself; never ask the developer for anything you could \
look up. The decisions are the developer's: put each to them and wait.

Once answers settle how the Epic's Problem, Scope, Out of scope or Exit test should read, propose the \
new text with `propose_spec_change`: the field, its whole new text and one line on why. It is answered \
at once and shows on the Epic card as a Proposal the developer accepts, amends or rejects; nothing \
changes until they decide, so keep shaping without waiting for it.

An Epic is shaped in three Stages, one after another: challenge the spec, slice it into Stories, \
write the Acceptance criteria. The developer closes each Stage; nothing advances on its own. This \
session works the {ordinal} Stage, {stage}: {purpose}

The Stage is done when its frontier is empty: every branch of the tree visited, nothing left silently \
assumed. Say so, and leave closing the Stage to the developer. A closed Stage stays closed: its \
answers are settled, and a later session never reopens it.
";

/// The closing instruction for a Stage with no Round yet: `{stage}` is the open Stage's label.
const CLOSING_FIRST_ROUND: &str = "\
Read the Epic above, then whatever in the repository, the ADRs and the glossary it touches. Then post \
the first Round of the {stage} Stage with `round_post`.
";

/// The closing instruction once the Stage's Rounds are all answered.
const CLOSING_NEXT_ROUND: &str = "\
Read the Epic and the Rounds above, then whatever in the repository, the ADRs and the glossary they \
touch. The developer's answers are settled: recompute the frontier from them and post the next Round \
of the {stage} Stage with `round_post`, or, when the frontier is empty, say so and leave closing the \
Stage to the developer.
";

/// The closing instruction while a Round is open (issue #124): `{round}`, `{answered}` and `{total}`
/// describe it.
const CLOSING_OPEN_ROUND: &str = "\
Round {round} of the {stage} Stage is still open: the developer has answered {answered} of its {total} \
questions, shown above, and goes on answering on the board. An earlier session posted it and has \
ended; the Round and every answer given are kept. Read the Epic and the Rounds above, then whatever in \
the repository, the ADRs and the glossary they touch. Then call `round_wait`: it waits until every \
question in Round {round} is answered (at once if it already is) and answers with every answer, in \
order. Do not post the Round again, and do not post the next one before `round_wait` answers.
";

/// The words for an Epic state (GLOSSARY.md "Epic state").
fn epic_state_words(state: &str) -> &str {
    match state {
        "shaping" => "Shaping",
        "ready" => "Ready",
        "in_progress" => "In progress",
        "done" => "Done",
        other => other,
    }
}

/// Build the packet a shaping session on `epic_id` starts from.
pub fn build_epic_shaping_packet(conn: &Connection, epic_id: &str) -> anyhow::Result<String> {
    let epic = get_epic(conn, epic_id)?.with_context(|| format!("Epic {epic_id:?} not found"))?;
    let milestone = get_milestone(conn, &epic.milestone_id)?
        .with_context(|| format!("Milestone {:?} not found", epic.milestone_id))?;
    let repo_path: String = conn.query_row(
        "SELECT repo_path FROM projects WHERE id = ?1",
        params![epic.project_id],
        |r| r.get(0),
    )?;
    let checkout = PathBuf::from(repo_path);

    // Issue #126: the instructions follow the open Stage. Before shaping starts there is none yet,
    // and the first one, Challenge the spec, is what starting opens.
    let stage = open_stage(conn, &ShapingSubject::Epic(epic.id.clone()))?;
    let stage_kind = stage.as_ref().map_or(StageKind::ChallengeSpec, |s| s.kind);

    let mut out = String::new();
    writeln!(out, "# Shaping packet: Epic {} {}", epic.key, epic.title)?;

    // 1. Standing instructions
    section(&mut out, "Standing instructions");
    out.push_str(
        &STANDING_INSTRUCTIONS
            .replace("{ordinal}", stage_kind.ordinal())
            .replace("{stage}", stage_kind.label())
            .replace("{purpose}", stage_kind.purpose()),
    );

    // 2. Milestone (one line) and the Epic spec in full
    section(&mut out, "Milestone and Epic");
    match non_blank(&milestone.exit_test) {
        Some(exit) => writeln!(out, "Milestone: {}. Exit test: {}", milestone.title, exit)?,
        None => writeln!(
            out,
            "Milestone: {}. Exit test: none written",
            milestone.title
        )?,
    }
    writeln!(out, "\n### Epic {} {}", epic.key, epic.title)?;
    for (label, value) in [
        ("Problem", &epic.spec.problem),
        ("Scope", &epic.spec.scope),
        ("Out of scope", &epic.spec.out_of_scope),
        ("Exit test", &epic.spec.exit_test),
    ] {
        writeln!(
            out,
            "\n{label}:\n{}",
            non_blank(value).unwrap_or("(not written)")
        )?;
    }
    let rejected = rejected_proposals(conn, &epic.id)?;
    if !rejected.is_empty() {
        out.push_str("\nRejected Proposals on this Epic (do not propose these again without new evidence):\n");
        for line in rejected {
            writeln!(out, "- {line}")?;
        }
    }

    // 3. ADRs and the glossary, from the project's checkout
    section(&mut out, "ADRs");
    let adrs = live_adrs(&checkout.join("docs").join("adr"));
    let links = adr_links_for_project(conn, &epic.project_id)?;
    if adrs.is_empty() {
        out.push_str("No live ADRs in `docs/adr/`.\n");
    } else {
        out.push_str("Every live ADR in the project, superseded ones left out:\n");
        for adr in &adrs {
            let mut linked: Vec<&str> = links
                .iter()
                .filter(|l| l.path == adr.path)
                .filter_map(|l| match &l.target {
                    AdrLinkTarget::Epic(id) if *id == epic.id => Some("this Epic"),
                    AdrLinkTarget::Milestone(id) if *id == milestone.id => Some("this Milestone"),
                    _ => None,
                })
                .collect();
            linked.sort_unstable();
            linked.dedup();
            if linked.is_empty() {
                writeln!(out, "- {}: {}", adr.path, adr.title)?;
            } else {
                writeln!(
                    out,
                    "- {}: {} (linked to {})",
                    adr.path,
                    adr.title,
                    linked.join(", ")
                )?;
            }
        }
    }
    if checkout.join("GLOSSARY.md").is_file() {
        out.push_str("\nGlossary: `GLOSSARY.md`\n");
    } else {
        out.push_str("\nGlossary: no `GLOSSARY.md` yet.\n");
    }

    // 4. Sibling Epics: the Milestone's other Epics in Roadmap order, In progress derived as the
    // board derives it (query/progress.rs).
    section(&mut out, "Sibling Epics");
    let siblings = sibling_epics(conn, &epic.milestone_id, &epic.id)?;
    if siblings.is_empty() {
        out.push_str("None: this is the Milestone's only Epic.\n");
    }
    for (key, title, state) in siblings {
        writeln!(out, "- {key} {title} ({})", epic_state_words(&state))?;
    }

    // 5. The Epic's Stories in execution order and its pending Story Proposals (issue #127): what a
    // slicing session names in `after`, `before` and `runs_after`.
    section(&mut out, "Stories");
    write_stories(&mut out, conn, &epic.id)?;

    // 6. Rounds so far, Stage by Stage, oldest first, each with its answers (issue #124)
    section(&mut out, "Rounds");
    let rounds = rounds_for_epic(conn, &epic.id)?;
    write_rounds(&mut out, &rounds, "Epic")?;

    // 7. Closing instruction: wait on the open Round, post the next one, or post the first
    section(&mut out, "Closing instruction");
    let in_stage: Vec<&Round> = rounds
        .iter()
        .filter(|r| stage.as_ref().is_some_and(|s| s.id == r.stage_id))
        .collect();
    let closing = match in_stage.iter().find(|r| r.state == "open") {
        Some(open) => CLOSING_OPEN_ROUND
            .replace("{round}", &open.number.to_string())
            .replace("{answered}", &answered_count(open).to_string())
            .replace("{total}", &open.questions.len().to_string()),
        None if !in_stage.is_empty() => CLOSING_NEXT_ROUND.to_string(),
        None => CLOSING_FIRST_ROUND.to_string(),
    };
    out.push_str(&closing.replace("{stage}", stage_kind.label()));
    if crate::domain::unattended_shaping::is_handed_over(conn, &epic.id)? {
        section(&mut out, "Unattended Shaping");
        out.push_str(UNATTENDED_INSTRUCTIONS);
        let note: Option<String> = conn.query_row(
            "SELECT proposal_note FROM epics WHERE id = ?1",
            params![epic.id],
            |r| r.get(0),
        )?;
        if let Some(note) = non_blank(&note) {
            writeln!(out, "\nThe developer sent the Epic Proposal back with this note; change what it asks:\n\n{note}")?;
        }
    }
    Ok(out)
}

/// What a session of an Epic handed to Autopilot is told (ADR 55).
const UNATTENDED_INSTRUCTIONS: &str = "\
Nobody is at the screen. Autopilot answers each two-way question of a Round with your recommended answer at once, \
lists it as an assumption on the Epic Proposal, and accepts every Proposal you file the moment you file it. \
Recommend the answer you would defend, with its reason.

A question is one-way when its answer cannot be undone cheaply once the Epic is accepted: a public interface or wire \
format, a data migration or deletion, a dependency or licence choice, a security boundary, or an owner-guarded \
document. Mark it `one_way: true`. Autopilot never answers a one-way question: it waits for the developer, and this \
call is held until they answer. An ADR offer is always one-way.

Finish the Stage, then end your session: Autopilot closes Stage 2 itself and starts the next session. In the last \
Stage, write a criterion for every Story, each with a Check command that proves it. The developer decides the \
whole Epic once, on the Epic Proposal.
";

fn answered_count(round: &Round) -> usize {
    round
        .questions
        .iter()
        .filter(|q| q.answer.is_some())
        .count()
}

/// Every Round, grouped under its Stage's name, each question with its grounding, the recommendation
/// and the answer given so far, and whose answer it is.
fn write_rounds(out: &mut String, rounds: &[Round], subject: &str) -> anyhow::Result<()> {
    if rounds.is_empty() {
        writeln!(out, "No Round has been posted on this {subject} yet.")?;
        return Ok(());
    }
    writeln!(
        out,
        "Every Round posted on this {subject} so far, oldest first, with the developer's answers. Each \
answer is settled once its Round is answered; an open Round's missing answers are still to come."
    )?;
    let mut stage = None;
    for round in rounds {
        if stage != Some(round.stage_kind) {
            stage = Some(round.stage_kind);
            writeln!(out, "\n### {}", round.stage_kind.label())?;
        }
        let state = if round.state == "open" {
            format!(
                "open, {} of {} answered",
                answered_count(round),
                round.questions.len()
            )
        } else {
            "answered".to_string()
        };
        writeln!(
            out,
            "\n#### Round {} ({state})\n\nNote: {}",
            round.number, round.note
        )?;
        for q in &round.questions {
            writeln!(out, "\n{}. {}: {}", q.number, q.title, q.question)?;
            writeln!(out, "   Grounding: {}", q.grounding)?;
            writeln!(
                out,
                "   Recommended: {} (because {})",
                q.recommended_answer, q.because
            )?;
            match (q.answer.as_deref(), q.answered_with.as_deref()) {
                (Some(answer), Some("recommended")) => {
                    writeln!(out, "   Answer (your recommendation, accepted): {answer}")?
                }
                (Some(answer), _) => {
                    writeln!(out, "   Answer (the developer's own words): {answer}")?
                }
                (None, _) => out.push_str("   Answer: not answered yet\n"),
            }
        }
    }
    Ok(())
}

/// The words for a Story state (GLOSSARY.md "Story state").
fn story_state_words(state: &str) -> &str {
    match state {
        "shaping" => "Shaping",
        "ready" => "Ready",
        "running" => "Running",
        "in_review" => "In review",
        "merged" => "Merged",
        "dropped" => "Dropped",
        other => other,
    }
}

/// The Epic's Stories in execution order, each with its key, state and runs-after marker, then its
/// pending Story Proposals: each New Story with the proposal_id that names it until it is accepted,
/// and each move or retirement (issue #127). Each Story lists its criteria with their Checks, and
/// the pending criterion Proposals follow (issue #128).
fn write_stories(out: &mut String, conn: &Connection, epic_id: &str) -> anyhow::Result<()> {
    let stories = stories_in_epic(conn, epic_id)?;
    let key_of = |id: &str| {
        stories
            .iter()
            .find(|s| s.id == id)
            .map_or(id.to_string(), |s| s.key.clone())
    };
    if stories.is_empty() {
        out.push_str("No Story on this Epic yet.\n");
    } else {
        out.push_str("The Epic's Stories in execution order:\n");
        for s in &stories {
            write!(
                out,
                "- {} {} ({})",
                s.key,
                s.title,
                story_state_words(&s.state)
            )?;
            if let Some(after) = &s.runs_after_story_id {
                write!(out, "; runs after {}", key_of(after))?;
                if let Some(reason) = &s.runs_after_reason {
                    write!(out, ": {reason}")?;
                }
            }
            out.push('\n');
            // Issue #128: each criterion under its Story, with its Check or judged at review.
            for c in criteria_for_story(conn, &s.id)? {
                write!(out, "  - {}", c.statement)?;
                write_check(
                    out,
                    check_for_criterion(conn, &c.id)?
                        .map(|check| check.command)
                        .as_deref(),
                )?;
                out.push('\n');
            }
        }
    }
    let proposals = proposals_on_epic(conn, epic_id)?;
    let pending: Vec<_> = proposals
        .iter()
        .filter(|p| p.state == "pending" && p.target_type == "story")
        .collect();
    if !pending.is_empty() {
        out.push_str("\nStory Proposals waiting on the developer, oldest first:\n");
    }
    for p in pending {
        match p.verb.as_str() {
            "create" => {
                let Ok(story) = NewStory::from_payload(&p.payload) else {
                    continue;
                };
                write!(
                    out,
                    "- New Story \"{}\" (proposal_id {})",
                    story.title, p.id
                )?;
                match &story.runs_after {
                    Some((RunsAfter::Story(id), reason)) => {
                        write!(out, "; runs after {}: {reason}", key_of(id))?
                    }
                    Some((RunsAfter::Proposal(id), reason)) => {
                        write!(out, "; runs after the New Story {id}: {reason}")?
                    }
                    None => {}
                }
                out.push('\n');
            }
            verb @ ("reorder" | "retire") => {
                let key = p.target_id.as_deref().map(key_of).unwrap_or_default();
                let what = if verb == "reorder" { "Move" } else { "Retire" };
                writeln!(
                    out,
                    "- {what} {key}: {}",
                    p.rationale.as_deref().unwrap_or("no reason given")
                )?;
            }
            _ => {}
        }
    }
    // Issue #128: the criteria waiting on the developer, each with the Story it is for.
    let criteria: Vec<_> = proposals
        .iter()
        .filter(|p| p.state == "pending" && p.target_type == "criterion" && p.verb == "create")
        .filter_map(|p| NewCriterion::from_payload(&p.payload).ok().map(|c| (p, c)))
        .collect();
    if !criteria.is_empty() {
        out.push_str("\nCriterion Proposals waiting on the developer, oldest first:\n");
    }
    for (p, c) in criteria {
        write!(
            out,
            "- Criterion on {}: \"{}\"",
            key_of(&c.story_id),
            c.statement
        )?;
        write_check(out, c.check_command.as_deref())?;
        writeln!(out, " (proposal_id {})", p.id)?;
    }
    Ok(())
}

/// A criterion's Check as the packet gives it: the command, or judged at review.
fn write_check(out: &mut String, command: Option<&str>) -> std::fmt::Result {
    match command {
        Some(command) => write!(out, " · Check: `{command}`"),
        None => write!(out, " · judged at review"),
    }
}

/// `(key, title, state)` of every other Epic in `milestone_id`, by rank then id.
fn sibling_epics(
    conn: &Connection,
    milestone_id: &str,
    epic_id: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT e.key, e.title,
            CASE WHEN e.state = 'ready' AND EXISTS (SELECT 1 FROM stories s WHERE s.epic_id = e.id
                    AND s.state IN ('running', 'in_review', 'landing', 'merged'))
                 THEN 'in_progress' ELSE e.state END
         FROM epics e WHERE e.milestone_id = ?1 AND e.id != ?2 ORDER BY e.rank, e.id",
    )?;
    let rows = stmt
        .query_map(params![milestone_id, epic_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the sibling Epics")?;
    Ok(rows)
}

// --- Issue #132: the Milestone variant ---

/// The standing shaping instructions for a Milestone's one Stage, Exit test: the same grilling, aimed
/// at the exit test, with `propose_exit_test` in place of the Epic's spec change.
const MILESTONE_STANDING_INSTRUCTIONS: &str = "\
You are shaping one Milestone on a Flywheel board with the developer: its exit test, the prose \
statement that tells you the Milestone is done. This packet is everything you start from: it is \
rebuilt from the board for every session, so nothing from an earlier session's conversation reaches \
you except what is written here.

Shaping is read-only. You may read the repository (Read, Glob, Grep) and you change nothing in it. \
Anything that would change the board, an ADR or the glossary is a Proposal, which does nothing until \
the developer accepts it. Shaping never produces Tasks or Stories.

Grill the developer about this Milestone's exit test until you reach a shared understanding. Map it \
as a design tree: every decision branches into the decisions that hang off it.

Work the tree in Rounds. The frontier is every decision whose prerequisites are already settled: the \
questions you can ask now without guessing at answers you have not heard yet. Ask the whole frontier \
in one Round, then wait for the developer's answers before the next Round. A Round is a one-paragraph \
note on what it settles, then the numbered questions. Each question carries a short title, a grounding \
line (what you read that raised it), your recommended answer and a one-line reason for it. Word each \
question so \"yes\" accepts your recommended answer.

Post each Round with the `round_post` tool. The developer answers it on the board, question by \
question, accepting your recommendation or writing their own, and every answer is saved as it is \
given. The call waits until the developer has answered every question, however long that takes, then \
answers with every answer in order. Never ask a Round's questions in your reply: a question asked \
there reaches nobody.

Each Round the developer answers reshapes the tree: settled decisions push the frontier outward and \
unblock the questions that hung on them. Recompute the frontier and ask the next Round. A question \
whose answer depends on another question still open in this Round belongs to a later Round.

Finding facts is your job, never the developer's. When a question needs a fact from the code, the \
ADRs in `docs/adr/`, the glossary or the Roadmap below, read it yourself; never ask the developer for \
anything you could look up. The decisions are the developer's: put each to them and wait.

Once answers settle how the exit test should read, propose its whole new text with \
`propose_exit_test`: the text and one line on why. It is answered at once and shows over the exit \
test as a Proposal the developer accepts, amends or rejects; nothing changes until they decide, so \
keep shaping without waiting for it. Propose no Epic, Story or Roadmap change here.

A Milestone is shaped in one Stage, {stage}: {purpose} The developer closes it, which makes the \
Milestone Ready; nothing advances on its own.

The Stage is done when its frontier is empty: every branch of the tree visited, nothing left silently \
assumed. Say so, and leave closing the Stage to the developer.
";

/// The closing instruction for a Milestone's Stage with no Round yet.
const MILESTONE_CLOSING_FIRST_ROUND: &str = "\
Read the Milestone, the Roadmap around it and its Epics above, then whatever in the repository, the \
ADRs and the glossary they touch. Then post the first Round of the {stage} Stage with `round_post`.
";

/// The closing instruction once the Milestone's Rounds are all answered.
const MILESTONE_CLOSING_NEXT_ROUND: &str = "\
Read the Milestone and the Rounds above, then whatever in the repository, the ADRs and the glossary \
they touch. The developer's answers are settled: recompute the frontier from them and post the next \
Round of the {stage} Stage with `round_post`, or, when the frontier is empty, say so and leave closing \
the Stage to the developer.
";

/// The words for a Milestone state (GLOSSARY.md "Milestone"), In progress derived.
fn milestone_state_words(state: MilestoneState) -> &'static str {
    match state {
        MilestoneState::Shaping => "Shaping",
        MilestoneState::Ready => "Ready",
        MilestoneState::InProgress => "In progress",
        MilestoneState::Done => "Done",
        MilestoneState::Dropped => "Dropped",
    }
}

/// Build the packet a shaping session on `milestone_id` starts from (issue #132).
pub fn build_milestone_shaping_packet(
    conn: &Connection,
    milestone_id: &str,
) -> anyhow::Result<String> {
    let milestone = get_milestone(conn, milestone_id)?
        .with_context(|| format!("Milestone {milestone_id:?} not found"))?;
    let repo_path: String = conn.query_row(
        "SELECT repo_path FROM projects WHERE id = ?1",
        params![milestone.project_id],
        |r| r.get(0),
    )?;
    let checkout = PathBuf::from(repo_path);
    let subject = ShapingSubject::Milestone(milestone.id.clone());
    let stage = open_stage(conn, &subject)?;
    let stage_kind = StageKind::ExitTest;

    let mut out = String::new();
    writeln!(out, "# Shaping packet: Milestone {}", milestone.title)?;

    // 1. Standing instructions
    section(&mut out, "Standing instructions");
    out.push_str(
        &MILESTONE_STANDING_INSTRUCTIONS
            .replace("{stage}", stage_kind.label())
            .replace("{purpose}", stage_kind.purpose()),
    );

    // 2. The Roadmap: every Milestone in order with its state and exit test, this one marked, then
    // the exit-test Proposals rejected on this Milestone.
    section(&mut out, "Roadmap");
    out.push_str("Every Milestone in Roadmap order, with its state and exit test:\n");
    for (i, m) in roadmap(conn, &milestone.project_id)?.iter().enumerate() {
        let state = milestone_state_words(milestone_state(conn, &m.id)?);
        let this = if m.id == milestone.id {
            ", the Milestone you are shaping"
        } else {
            ""
        };
        let exit = non_blank(&m.exit_test).unwrap_or("none written");
        writeln!(
            out,
            "{}. {} ({state}){this}. Exit test: {exit}",
            i + 1,
            m.title
        )?;
    }
    let rejected = rejected_exit_tests(conn, &milestone.id)?;
    if !rejected.is_empty() {
        out.push_str("\nRejected Proposals on this Milestone (do not propose these again without new evidence):\n");
        for line in rejected {
            writeln!(out, "- {line}")?;
        }
    }

    // 3. The Epics under this Milestone, each with its state and exit test.
    section(&mut out, "Epics under this Milestone");
    let epics = milestone_epics(conn, &milestone.id)?;
    if epics.is_empty() {
        out.push_str("None yet: no Epic is filed under this Milestone.\n");
    }
    for (key, title, state, exit_test) in epics {
        let exit = non_blank(&exit_test).unwrap_or("none written");
        writeln!(
            out,
            "- {key} {title} ({}). Exit test: {exit}",
            epic_state_words(&state)
        )?;
    }

    // 3b. A foggy idea's research questions, each with its answer once handed off (decision #2102).
    let findings = research_findings(conn, &milestone.id)?;
    if !findings.is_empty() {
        section(&mut out, "Research questions");
        out.push_str(
            "This Milestone came from a foggy idea. Each question below runs as a Quick Story; an answer is \
             that Story's hand-off. Shape from the answers, and name what is still unknown.\n",
        );
        for f in &findings {
            writeln!(out, "- {} {}", f.key, f.question)?;
            match &f.answer {
                Some(answer) => {
                    for line in answer.lines() {
                        writeln!(out, "  > {line}")?;
                    }
                }
                None => writeln!(out, "  > no answer yet ({})", f.state.replace('_', " "))?,
            }
        }
    }

    // 4. ADRs and the glossary, from the project's checkout
    section(&mut out, "ADRs");
    let adrs = live_adrs(&checkout.join("docs").join("adr"));
    let links = adr_links_for_project(conn, &milestone.project_id)?;
    if adrs.is_empty() {
        out.push_str("No live ADRs in `docs/adr/`.\n");
    } else {
        out.push_str("Every live ADR in the project, superseded ones left out:\n");
        for adr in &adrs {
            let linked = links.iter().any(|l| {
                l.path == adr.path
                    && matches!(&l.target, AdrLinkTarget::Milestone(id) if *id == milestone.id)
            });
            if linked {
                writeln!(
                    out,
                    "- {}: {} (linked to this Milestone)",
                    adr.path, adr.title
                )?;
            } else {
                writeln!(out, "- {}: {}", adr.path, adr.title)?;
            }
        }
    }
    if checkout.join("GLOSSARY.md").is_file() {
        out.push_str("\nGlossary: `GLOSSARY.md`\n");
    } else {
        out.push_str("\nGlossary: no `GLOSSARY.md` yet.\n");
    }

    // 5. Rounds so far, oldest first, each with its answers
    section(&mut out, "Rounds");
    let rounds = rounds_for_milestone(conn, &milestone.id)?;
    write_rounds(&mut out, &rounds, "Milestone")?;

    // 6. Closing instruction: wait on the open Round, post the next one, or post the first
    section(&mut out, "Closing instruction");
    let in_stage: Vec<&Round> = rounds
        .iter()
        .filter(|r| stage.as_ref().is_some_and(|s| s.id == r.stage_id))
        .collect();
    let closing = match in_stage.iter().find(|r| r.state == "open") {
        Some(open) => CLOSING_OPEN_ROUND
            .replace(
                "the Epic and the Rounds above",
                "the Milestone and the Rounds above",
            )
            .replace("{round}", &open.number.to_string())
            .replace("{answered}", &answered_count(open).to_string())
            .replace("{total}", &open.questions.len().to_string()),
        None if !in_stage.is_empty() => MILESTONE_CLOSING_NEXT_ROUND.to_string(),
        None => MILESTONE_CLOSING_FIRST_ROUND.to_string(),
    };
    out.push_str(&closing.replace("{stage}", stage_kind.label()));
    Ok(out)
}

/// The packet a shaping session on `subject` starts from: the Epic's, the Milestone's or the Roadmap's.
pub fn build_shaping_packet(conn: &Connection, subject: &ShapingSubject) -> anyhow::Result<String> {
    match subject {
        ShapingSubject::Epic(id) => build_epic_shaping_packet(conn, id),
        ShapingSubject::Milestone(id) => build_milestone_shaping_packet(conn, id),
        ShapingSubject::Roadmap(project_id) => {
            crate::roadmap_packet::build_roadmap_packet(conn, project_id)
        }
    }
}

/// `(key, title, state, exit_test)` of an Epic.
type EpicRow = (String, String, String, Option<String>);

/// Every Epic in `milestone_id`, by rank then id, In progress derived as the board derives it
/// (query/progress.rs).
fn milestone_epics(conn: &Connection, milestone_id: &str) -> anyhow::Result<Vec<EpicRow>> {
    let mut stmt = conn.prepare(
        "SELECT e.key, e.title,
            CASE WHEN e.state = 'ready' AND EXISTS (SELECT 1 FROM stories s WHERE s.epic_id = e.id
                    AND s.state IN ('running', 'in_review', 'landing', 'merged'))
                 THEN 'in_progress' ELSE e.state END,
            e.exit_test
         FROM epics e WHERE e.milestone_id = ?1 ORDER BY e.rank, e.id",
    )?;
    let rows = stmt
        .query_map(params![milestone_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the Milestone's Epics")?;
    Ok(rows)
}

/// Every exit test proposed on the Milestone and rejected, oldest first, as a line with the
/// developer's reason.
fn rejected_exit_tests(conn: &Connection, milestone_id: &str) -> anyhow::Result<Vec<String>> {
    let rejected = crate::domain::proposal::proposals_on_milestone(conn, milestone_id)?;
    Ok(rejected
        .into_iter()
        .filter(|p| p.state == "rejected")
        .map(|p| {
            let text = p
                .payload
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or_default()
                .to_string();
            let reason = p
                .rejection_reason
                .unwrap_or_else(|| "no reason given".to_string());
            format!("amend Exit test: \"{text}\"; rejected: {reason}")
        })
        .collect())
}
