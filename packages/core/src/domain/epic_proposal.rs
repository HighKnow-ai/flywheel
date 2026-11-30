//! The Epic Proposal (#2116, decision #2093): an Epic in Shaping whose shaping is done and that waits
//! for the Developer's one decision. `epics.proposed_at` is set while it waits.
//!
//! The Developer decides in one of two ways. [`accept_epic_proposal`] writes the grant
//! (`authority::grant_epic_in_tx`), moves the Epic to Ready and makes its Stories Ready, in one
//! transaction. [`send_back_epic_proposal`] returns the Epic to Shaping with a required note.
//! Both are the Developer's acts: Authority refuses Autopilot and every agent.
//!
//! A Story that stays with the Developer is an exception ([`ExceptionReason`]). Each exception is
//! settled on its own card ([`choose_for_story`]) and never blocks the other Stories. [`epic_proposal`]
//! is the read model of the view: the verdict numbers, the exception cards first, the Stories, and
//! their waves.

use std::collections::BTreeMap;

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;

use crate::domain::acceptance_criterion::criteria_for_story;
use crate::domain::authority::{grant_epic_in_tx, require, Act, Record};
use crate::domain::check::check_for_criterion;
use crate::domain::epic::{set_epic_state_in_tx, EpicState};
use crate::domain::session_policy::parked_reason;
use crate::domain::shape_check::{
    shape_check, shape_input_for_story, story_size, ShapeCheck, ShapeRefusal,
};
use crate::domain::stage::close_open_stages_of_epic_in_tx;
use crate::domain::story::{set_story_state_in_tx, stories_in_epic, StoryState};
use crate::domain::story_lane::{story_lane, LaneSource};
use crate::domain::story_spend::{approve_caps_in_tx, story_spend};
use crate::domain::unattended_shaping::{assumptions_for_epic, Assumption};
use crate::domain::{now, record_event, EventScope};

/// What the Developer chose on a Story's exception card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProposalChoice {
    /// "I judge it at review" or "I run it": the Story is Ready and Autopilot never merges it.
    Owner,
    /// "Ask Shaping for a Check": the Story stays in Shaping while the other Stories start.
    Shaping,
}

impl ProposalChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            ProposalChoice::Owner => "owner",
            ProposalChoice::Shaping => "shaping",
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "owner" => Ok(ProposalChoice::Owner),
            "shaping" => Ok(ProposalChoice::Shaping),
            other => anyhow::bail!("{other:?} is not a choice on an exception card"),
        }
    }
}

/// Why a Story stays with the Developer. Unattended Shaping (#2117) adds the lane and spend reasons
/// here; each is one more variant and one more arm of [`exception_reasons`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExceptionReason {
    /// Autopilot builds it to review and never merges it.
    PrepareOnly,
    /// Criteria with no Check, by statement.
    NoCheck { criteria: Vec<String> },
    /// The session policy parked it.
    Parked { reason: String },
    /// The Shape check refuses it (#2117): each reason as a sentence. A criterion with no Check is the
    /// `NoCheck` card, so it is not repeated here.
    ShapeCheck { reasons: Vec<String> },
}

impl ExceptionReason {
    /// Lower is shown first.
    fn order(&self) -> u8 {
        match self {
            ExceptionReason::PrepareOnly => 0,
            ExceptionReason::NoCheck { .. } => 1,
            ExceptionReason::Parked { .. } => 2,
            ExceptionReason::ShapeCheck { .. } => 3,
        }
    }
}

/// Who takes a Story once the Epic is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TakenBy {
    Autopilot,
    You,
    /// Stays in Shaping.
    Shaping,
}

/// A Story that blocks another, as the wave graph draws the edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocker {
    pub story_id: String,
    pub key: String,
    /// The blocker stays with the Developer, so the edge waits on the Developer's merge (dashed).
    pub waits_on_owner: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalCriterion {
    pub id: String,
    pub statement: String,
    pub has_check: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalStory {
    pub id: String,
    pub key: String,
    pub title: String,
    /// 1-based: one past the highest wave among the Stories that block it ([`story_blockers`]).
    pub wave: u32,
    pub blocked_by: Vec<Blocker>,
    pub criteria: Vec<ProposalCriterion>,
    pub checks: u32,
    pub reasons: Vec<ExceptionReason>,
    pub choice: Option<ProposalChoice>,
    pub taken_by: TakenBy,
    /// What Shaping expects the Story to cost and the most it may cost; Accept approves the cap.
    pub spend: ProposalSpend,
    /// Shaping's size estimate: `S`, `M` or `L`.
    pub size: Option<String>,
    /// The stored Risk lane and where it came from.
    pub lane: Option<ProposalLane>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalLane {
    /// `contained`, `wide` or `one_way`.
    pub lane: String,
    /// `shaping` (a guess from the paths the Story names) or `landing` (the real diff).
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalSpend {
    pub line_usd: Option<f64>,
    pub cap_usd: Option<f64>,
}

/// The numbers of the verdict line: "Autopilot can take `autopilot` of `total` Stories on its own.
/// `need_you` need you first".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub total: u32,
    pub autopilot: u32,
    /// Exception cards the Developer has not settled.
    pub need_you: u32,
    /// Settled to stay with the Developer.
    pub with_you: u32,
    /// Settled to stay in Shaping.
    pub in_shaping: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpicProposalView {
    pub epic_id: String,
    pub project_id: String,
    pub key: String,
    pub title: String,
    pub problem: Option<String>,
    pub scope: Option<String>,
    pub out_of_scope: Option<String>,
    pub exit_test: Option<String>,
    pub proposed_at: String,
    pub verdict: Verdict,
    /// The Stories that stay with the Developer, unsettled first. Each Story appears here once.
    pub exceptions: Vec<ProposalStory>,
    /// Every Story in Epic order.
    pub stories: Vec<ProposalStory>,
    /// Story ids by wave: `waves[0]` is wave 1.
    pub waves: Vec<Vec<String>>,
    /// The two-way questions unattended Shaping answered with its recommendation. The Developer sees
    /// each one before Accept.
    pub assumptions: Vec<Assumption>,
    /// The key of the Story the Accept label names ("Accept: start FLY-21 now"): the first wave-1
    /// Story Autopilot takes.
    pub first_start_key: Option<String>,
}

/// The Story blockers of an Epic's Stories: blocked Story id to the ids of the Stories that block it.
/// An Epic or an issue as a blocker is not a Story, so it does not order the waves.
pub fn story_blockers(
    conn: &Connection,
    epic_id: &str,
) -> anyhow::Result<BTreeMap<String, Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT b.story_id, b.blocker_story_id FROM story_blockers b \
         JOIN stories s ON s.id = b.story_id \
         WHERE s.epic_id = ?1 AND b.blocker_story_id IS NOT NULL \
         ORDER BY b.id",
    )?;
    let mut blockers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in stmt.query_map(params![epic_id], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (story, blocker): (String, String) = row?;
        blockers.entry(story).or_default().push(blocker);
    }
    Ok(blockers)
}

/// The wave of each Story: 1 plus the highest wave among its blockers. `order` is the Epic's order;
/// a blocker outside `order` is ignored, and a cycle puts the Stories on it in the last wave.
pub fn wave_numbers(
    order: &[String],
    blockers: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, u32> {
    let mut waves: BTreeMap<String, u32> = BTreeMap::new();
    let in_epic: std::collections::BTreeSet<&String> = order.iter().collect();
    let mut remaining: Vec<&String> = order.iter().collect();
    let mut wave = 1;
    while !remaining.is_empty() {
        let ready: Vec<&String> = remaining
            .iter()
            .copied()
            .filter(|id| {
                blockers.get(*id).is_none_or(|bs| {
                    bs.iter()
                        .filter(|b| in_epic.contains(b) && b != id)
                        .all(|b| waves.contains_key(b))
                })
            })
            .collect();
        // A cycle leaves nothing ready: the rest share this wave rather than loop.
        let take = if ready.is_empty() {
            remaining.clone()
        } else {
            ready
        };
        for id in &take {
            waves.insert((*id).clone(), wave);
        }
        remaining.retain(|id| !take.contains(id));
        wave += 1;
    }
    waves
}

fn exception_reasons(
    conn: &Connection,
    story_id: &str,
    prepare_only: bool,
    criteria: &[ProposalCriterion],
) -> anyhow::Result<Vec<ExceptionReason>> {
    let mut reasons = Vec::new();
    if prepare_only {
        reasons.push(ExceptionReason::PrepareOnly);
    }
    let unchecked: Vec<String> = criteria
        .iter()
        .filter(|c| !c.has_check)
        .map(|c| c.statement.clone())
        .collect();
    if !unchecked.is_empty() {
        reasons.push(ExceptionReason::NoCheck {
            criteria: unchecked,
        });
    }
    if let Some(reason) = parked_reason(conn, story_id)? {
        reasons.push(ExceptionReason::Parked { reason });
    }
    if let ShapeCheck::Refused(refusals) = shape_check(&shape_input_for_story(conn, story_id)?) {
        let reasons_of: Vec<String> = refusals
            .iter()
            .filter(|r| !matches!(r, ShapeRefusal::UncheckedCriteria { .. }))
            .map(ShapeRefusal::words)
            .collect();
        if !reasons_of.is_empty() {
            reasons.push(ExceptionReason::ShapeCheck {
                reasons: reasons_of,
            });
        }
    }
    Ok(reasons)
}

fn proposal_stories(conn: &Connection, epic_id: &str) -> anyhow::Result<Vec<ProposalStory>> {
    let stories: Vec<_> = stories_in_epic(conn, epic_id)?
        .into_iter()
        .filter(|s| s.state == StoryState::Shaping.as_str())
        .collect();
    let order: Vec<String> = stories.iter().map(|s| s.id.clone()).collect();
    let blockers = story_blockers(conn, epic_id)?;
    let waves = wave_numbers(&order, &blockers);

    let mut rows = Vec::new();
    for story in &stories {
        let (prepare_only, choice): (bool, Option<String>) = conn.query_row(
            "SELECT prepare_only, proposal_choice FROM stories WHERE id = ?1",
            params![story.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let choice = choice.as_deref().map(ProposalChoice::parse).transpose()?;
        let mut criteria = Vec::new();
        for criterion in criteria_for_story(conn, &story.id)? {
            criteria.push(ProposalCriterion {
                has_check: check_for_criterion(conn, &criterion.id)?.is_some(),
                id: criterion.id,
                statement: criterion.statement,
            });
        }
        let reasons = exception_reasons(conn, &story.id, prepare_only, &criteria)?;
        let spend = story_spend(conn, &story.id)?;
        let taken_by = if choice == Some(ProposalChoice::Shaping) || criteria.is_empty() {
            TakenBy::Shaping
        } else if !reasons.is_empty() || choice == Some(ProposalChoice::Owner) {
            TakenBy::You
        } else {
            TakenBy::Autopilot
        };
        rows.push(ProposalStory {
            id: story.id.clone(),
            key: story.key.clone(),
            title: story.title.clone(),
            wave: waves.get(&story.id).copied().unwrap_or(1),
            blocked_by: Vec::new(),
            checks: criteria.iter().filter(|c| c.has_check).count() as u32,
            criteria,
            reasons,
            choice,
            taken_by,
            spend: ProposalSpend {
                line_usd: spend.line_usd,
                cap_usd: spend.cap_usd,
            },
            size: story_size(conn, &story.id)?.map(|s| s.as_str().to_string()),
            lane: story_lane(conn, &story.id)?.map(|l| ProposalLane {
                lane: l.lane.as_str().to_string(),
                source: match l.source {
                    LaneSource::Shaping => "shaping",
                    LaneSource::Landing => "landing",
                }
                .to_string(),
            }),
        });
    }
    let held: BTreeMap<String, (String, bool)> = rows
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                (r.key.clone(), r.taken_by != TakenBy::Autopilot),
            )
        })
        .collect();
    for row in &mut rows {
        row.blocked_by = blockers
            .get(&row.id)
            .into_iter()
            .flatten()
            .filter_map(|id| {
                held.get(id).map(|(key, held)| Blocker {
                    story_id: id.clone(),
                    key: key.clone(),
                    waits_on_owner: *held,
                })
            })
            .collect();
    }
    Ok(rows)
}

/// The read model of the Epic Proposal view. `None` when the Epic waits for no decision.
pub fn epic_proposal(conn: &Connection, epic_id: &str) -> anyhow::Result<Option<EpicProposalView>> {
    let Some(epic) = crate::domain::epic::get_epic(conn, epic_id)? else {
        return Ok(None);
    };
    let proposed_at: Option<String> = conn.query_row(
        "SELECT proposed_at FROM epics WHERE id = ?1",
        params![epic_id],
        |r| r.get(0),
    )?;
    let Some(proposed_at) = proposed_at else {
        return Ok(None);
    };
    let stories = proposal_stories(conn, epic_id)?;

    let mut exceptions: Vec<ProposalStory> = stories
        .iter()
        .filter(|s| !s.reasons.is_empty())
        .cloned()
        .collect();
    exceptions.sort_by_key(|s| {
        (
            s.choice.is_some(),
            s.reasons.iter().map(ExceptionReason::order).min(),
        )
    });
    let count = |f: &dyn Fn(&ProposalStory) -> bool| stories.iter().filter(|s| f(s)).count() as u32;
    let verdict = Verdict {
        total: stories.len() as u32,
        autopilot: count(&|s| s.taken_by == TakenBy::Autopilot),
        need_you: exceptions.iter().filter(|s| s.choice.is_none()).count() as u32,
        with_you: count(&|s| s.choice == Some(ProposalChoice::Owner)),
        in_shaping: count(&|s| s.choice == Some(ProposalChoice::Shaping)),
    };
    let mut waves: Vec<Vec<String>> = Vec::new();
    for s in &stories {
        let at = s.wave as usize - 1;
        if waves.len() <= at {
            waves.resize(at + 1, Vec::new());
        }
        waves[at].push(s.id.clone());
    }
    let first_start_key = stories
        .iter()
        .filter(|s| s.taken_by == TakenBy::Autopilot)
        .min_by_key(|s| s.wave)
        .map(|s| s.key.clone());
    Ok(Some(EpicProposalView {
        epic_id: epic.id,
        project_id: epic.project_id,
        key: epic.key,
        title: epic.title,
        problem: epic.spec.problem,
        scope: epic.spec.scope,
        out_of_scope: epic.spec.out_of_scope,
        exit_test: epic.spec.exit_test,
        proposed_at,
        verdict,
        exceptions,
        stories,
        waves,
        assumptions: assumptions_for_epic(conn, epic_id)?,
        first_start_key,
    }))
}

/// One Epic Proposal that waits for the Developer: what a Needs you row reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingEpicProposal {
    pub epic_id: String,
    pub project_id: String,
    pub key: String,
    pub title: String,
    pub proposed_at: String,
    pub stories: u32,
    /// Exception cards not yet settled.
    pub exceptions: u32,
}

/// Every Epic Proposal that waits for a decision, oldest first: the query of the Needs you row at
/// rank 5.
pub fn waiting_epic_proposals(conn: &Connection) -> anyhow::Result<Vec<WaitingEpicProposal>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM epics WHERE proposed_at IS NOT NULL AND state = 'shaping' ORDER BY proposed_at, id",
    )?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the waiting Epic Proposals")?;
    let mut waiting = Vec::new();
    for id in ids {
        if let Some(view) = epic_proposal(conn, &id)? {
            waiting.push(WaitingEpicProposal {
                epic_id: view.epic_id,
                project_id: view.project_id,
                key: view.key,
                title: view.title,
                proposed_at: view.proposed_at,
                stories: view.verdict.total,
                exceptions: view.verdict.need_you,
            });
        }
    }
    Ok(waiting)
}

fn proposed_epic(tx: &Transaction, epic_id: &str) -> anyhow::Result<(String, String)> {
    let (project_id, key, state, proposed_at): (String, String, String, Option<String>) = tx
        .query_row(
            "SELECT project_id, key, state, proposed_at FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    anyhow::ensure!(
        state == "shaping" && proposed_at.is_some(),
        "Epic {key} waits for no decision"
    );
    Ok((project_id, key))
}

fn clear_proposal(tx: &Transaction, epic_id: &str, note: Option<&str>) -> anyhow::Result<()> {
    tx.execute(
        "UPDATE epics SET proposed_at = NULL, proposal_note = COALESCE(?1, proposal_note), updated_at = ?2 WHERE id = ?3",
        params![note, now(), epic_id],
    )?;
    Ok(())
}

/// Shaping hands the Epic to the Developer. Refused unless the Epic is in Shaping with a Story in
/// Shaping, or when it already waits.
pub fn submit_epic_proposal(
    conn: &mut Connection,
    actor_id: &str,
    epic_id: &str,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::Epic(epic_id))?;
    submit_in_tx(&tx, actor_id, epic_id)?;
    tx.commit()
        .context("failed to commit submit_epic_proposal")?;
    Ok(())
}

/// [`submit_epic_proposal`] inside the caller's transaction, without its Authority check: the caller
/// answers for the actor.
pub(crate) fn submit_in_tx(tx: &Transaction, actor_id: &str, epic_id: &str) -> anyhow::Result<()> {
    let (project_id, key, state, proposed_at): (String, String, String, Option<String>) = tx
        .query_row(
            "SELECT project_id, key, state, proposed_at FROM epics WHERE id = ?1",
            params![epic_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("Epic {epic_id:?} not found"))?;
    anyhow::ensure!(
        state == "shaping",
        "Epic {key} is {state}; only an Epic in Shaping is proposed"
    );
    anyhow::ensure!(
        proposed_at.is_none(),
        "Epic {key} already waits for a decision"
    );
    let stories: i64 = tx.query_row(
        "SELECT COUNT(*) FROM stories WHERE epic_id = ?1 AND state = 'shaping'",
        params![epic_id],
        |r| r.get(0),
    )?;
    anyhow::ensure!(stories > 0, "Epic {key} has no Story to propose");
    let at = now();
    tx.execute(
        "UPDATE epics SET proposed_at = ?1, updated_at = ?1 WHERE id = ?2",
        params![at, epic_id],
    )?;
    record_event(
        tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.proposal_submitted",
        &serde_json::json!({ "stories": stories, "label": format!("Proposed Epic {key} for acceptance") }),
        &at,
    )?;
    Ok(())
}

/// Settle one exception card (or clear it with `None`). Touches no other Story.
pub fn choose_for_story(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    choice: Option<ProposalChoice>,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let (epic_id, key, state): (String, String, String) = tx
        .query_row(
            "SELECT epic_id, key, state FROM stories WHERE id = ?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .with_context(|| format!("Story {story_id:?} not found"))?;
    let (project_id, _) = proposed_epic(&tx, &epic_id)?;
    anyhow::ensure!(
        state == StoryState::Shaping.as_str(),
        "{key} is not part of the Proposal"
    );
    let at = now();
    tx.execute(
        "UPDATE stories SET proposal_choice = ?1, updated_at = ?2 WHERE id = ?3",
        params![choice.map(ProposalChoice::as_str), at, story_id],
    )?;
    record_event(
        &tx,
        &project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&epic_id),
        },
        actor_id,
        "story.proposal_choice",
        &serde_json::json!({
            "field": "proposal_choice", "after": choice.map(ProposalChoice::as_str),
            "label": format!("Settled {key} on the Epic Proposal"),
        }),
        &at,
    )?;
    tx.commit().context("failed to commit choose_for_story")?;
    Ok(())
}

/// What Accept started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub grant_id: String,
    /// The Stories made Ready, in Epic order.
    pub ready_story_ids: Vec<String>,
    /// The Stories that stay in Shaping.
    pub shaping_story_ids: Vec<String>,
}

/// The Developer accepts the Epic: one grant, the Epic Ready, and its Stories Ready, in one
/// transaction. A Story with a `shaping` choice, or with no criterion, stays in Shaping. A Story that
/// stays with the Developer (an exception, settled or not) is made Ready as prepare-only, so
/// Autopilot never merges it. Never blocked by an unsettled card.
pub fn accept_epic_proposal(
    conn: &mut Connection,
    actor_id: &str,
    epic_id: &str,
) -> anyhow::Result<Accepted> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Grant, Record::Epic(epic_id))?;
    let (project_id, key) = proposed_epic(&tx, epic_id)?;
    let stories = proposal_stories(&tx, epic_id)?;
    set_epic_state_in_tx(
        &tx,
        actor_id,
        epic_id,
        EpicState::Ready,
        serde_json::json!({ "label": format!("Accepted Epic {key}") }),
    )?;
    let grant = grant_epic_in_tx(&tx, actor_id, epic_id)?;
    close_open_stages_of_epic_in_tx(&tx, actor_id, epic_id)?;
    let mut ready_story_ids = Vec::new();
    let mut shaping_story_ids = Vec::new();
    for story in &stories {
        if story.taken_by == TakenBy::Shaping {
            shaping_story_ids.push(story.id.clone());
            continue;
        }
        if story.taken_by == TakenBy::You {
            tx.execute(
                "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
                params![story.id],
            )?;
        }
        set_story_state_in_tx(&tx, actor_id, &story.id, StoryState::Ready)?;
        ready_story_ids.push(story.id.clone());
    }
    let capped = approve_caps_in_tx(&tx, &ready_story_ids)?;
    tx.execute(
        "UPDATE stories SET proposal_choice = NULL WHERE epic_id = ?1",
        params![epic_id],
    )?;
    clear_proposal(&tx, epic_id, None)?;
    let at = now();
    record_event(
        &tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.proposal_accepted",
        &serde_json::json!({
            "grant_id": grant.id, "ready": ready_story_ids.len(), "shaping": shaping_story_ids.len(),
            "caps_approved": capped,
            "label": format!("Accepted Epic {key}: {} Stories Ready", ready_story_ids.len()),
        }),
        &at,
    )?;
    tx.commit()
        .context("failed to commit accept_epic_proposal")?;
    Ok(Accepted {
        grant_id: grant.id,
        ready_story_ids,
        shaping_story_ids,
    })
}

/// The Developer sends the Epic back to Shaping. The note is required: a rejection with no reason
/// gives Shaping nothing to fix. It is kept on the Epic (`proposal_note`) and in the event.
pub fn send_back_epic_proposal(
    conn: &mut Connection,
    actor_id: &str,
    epic_id: &str,
    note: &str,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let note = note.trim();
    anyhow::ensure!(
        !note.is_empty(),
        "sending an Epic back to Shaping needs a note"
    );
    let (project_id, key) = proposed_epic(&tx, epic_id)?;
    tx.execute(
        "UPDATE stories SET proposal_choice = NULL WHERE epic_id = ?1",
        params![epic_id],
    )?;
    clear_proposal(&tx, epic_id, Some(note))?;
    record_event(
        &tx,
        &project_id,
        "epic",
        epic_id,
        EventScope {
            story_id: None,
            epic_id: Some(epic_id),
        },
        actor_id,
        "epic.proposal_sent_back",
        &serde_json::json!({ "note": note, "label": format!("Sent Epic {key} back to Shaping") }),
        &now(),
    )?;
    tx.commit()
        .context("failed to commit send_back_epic_proposal")?;
    Ok(())
}
