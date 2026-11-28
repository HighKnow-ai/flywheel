//! A red Merge gate of a Batch (ADR 0050). The landing tick reads the gate; this module decides and
//! acts, every write as Autopilot, so Authority checks the grant and each event carries its id.
//!
//! - A code red whose failing paths fall in the diff of one Story removes that Story. The request is
//!   closed, the Story gets a Correction row and goes back to Running, and the others land again as
//!   a new Landing.
//! - A red that traces to no one Story, or to several, splits the Batch in half: each half lands as
//!   its own Landing. A forge with no verdict as data splits too. A Batch of one Story has nothing to
//!   split, so a red of that Batch removes the Story.
//! - An infrastructure red removes nothing. The gate runs once more, and a second infrastructure red
//!   holds the Batch with a reason.
//! - A Story whose third Correction this is escalates: it stays In review, and the Needs you list
//!   shows it as Escalated with its corrections.
//!
//! [`decide`] is pure. [`act_on_red`] reads and closes through the [`LandingPort`], so a tick calls
//! it with the board lock free.

use rusqlite::{params, Connection};

use super::batch::{fail_batch, land_batch, LandingPort, LandingRead, Watch};
use crate::domain::authority::{require, Act, Record, AUTOPILOT_ACTOR_ID};
use crate::domain::run_ledger::{
    append_correction, correction_count, handed_off_head, ESCALATION_CORRECTIONS,
};
use crate::domain::story::{set_story_state_in_tx, StoryState};
use crate::domain::{record_event, EventScope};
use crate::forge::{Gate, GateClass, GateVerdict, RequestState};
use crate::ids::new_id;
use crate::notice::{Notice, Notices};
use crate::timestamp::now_rfc3339;

/// What a red Merge gate asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Red {
    /// Take this Story out of the Batch.
    Remove(String),
    /// Land each half of the Batch on its own.
    Split,
    /// No commit caused it: run the gate again, then hold.
    Infrastructure,
}

/// The files one Story of the Batch changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryPaths {
    pub story_id: String,
    pub paths: Vec<String>,
}

/// Decide what a red gate asks for. A failing path is traced when exactly one Story changed it, and
/// the red is traced when every failing path belongs to the same Story.
pub fn decide(verdict: Option<&GateVerdict>, stories: &[StoryPaths]) -> Red {
    if verdict.is_some_and(|v| v.class == GateClass::Infrastructure) {
        return Red::Infrastructure;
    }
    if let [only] = stories {
        return Red::Remove(only.story_id.clone());
    }
    let Some(verdict) = verdict.filter(|v| v.class == GateClass::Code) else {
        return Red::Split;
    };
    let mut owner: Option<&str> = None;
    for path in &verdict.failing_paths {
        let mut touching = stories.iter().filter(|s| s.paths.contains(path));
        match (touching.next(), touching.next()) {
            (Some(one), None) if owner.is_none_or(|o| o == one.story_id) => {
                owner = Some(&one.story_id);
            }
            _ => return Red::Split,
        }
    }
    owner.map_or(Red::Split, |id| Red::Remove(id.to_string()))
}

fn e_string(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

struct Member {
    id: String,
    key: String,
    head: Option<String>,
}

/// Act on a red Merge gate of an open request that `watch` names. It writes nothing when the read is
/// not an open request with a red gate, or the Batch is no longer `landing`. An error leaves the
/// board as it was, except for the Stories already moved, so the next tick tries again.
pub fn act_on_red(
    conn: &mut Connection,
    port: &mut dyn LandingPort,
    watch: &Watch,
    read: &LandingRead,
) -> Result<Notices, String> {
    let (Some(request), Gate::Red(evidence)) = (&read.request, &read.gate) else {
        return Ok(Notices::default());
    };
    if request.state != RequestState::Open {
        return Ok(Notices::default());
    }
    let (state, reruns): (String, i64) = conn
        .query_row(
            "SELECT state, gate_reruns FROM batches WHERE id = ?1",
            params![watch.batch_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(e_string)?;
    if state != "landing" {
        return Ok(Notices::default());
    }
    let members = landing_members(conn, &watch.batch_id)?;
    if members.is_empty() {
        return Ok(Notices::default());
    }
    let mut notices = Notices::one(Notice::new(&watch.project_id, "project", &watch.project_id));
    let verdict = port.gate_verdict(watch.forge, &watch.repo, &watch.branch);
    let paths = story_paths(conn, port, watch, &members, verdict.as_ref());
    let decision = decide(verdict.as_ref(), &paths);
    match decision {
        Red::Infrastructure if reruns == 0 => {
            match port.rerun_gate(watch.forge, &watch.repo, &watch.branch) {
                Ok(()) => {
                    conn.execute(
                        "UPDATE batches SET gate_reruns = gate_reruns + 1 WHERE id = ?1",
                        params![watch.batch_id],
                    )
                    .map_err(e_string)?;
                }
                Err(e) => hold(
                    conn,
                    watch,
                    &members,
                    &format!("the gate failed on infrastructure and could not run again: {e}"),
                    &mut notices,
                )?,
            }
        }
        Red::Infrastructure => hold(
            conn,
            watch,
            &members,
            &format!("the gate failed on infrastructure again after a re-run: {evidence}"),
            &mut notices,
        )?,
        Red::Remove(culprit) => {
            if let Err(refusal) = require(
                conn,
                AUTOPILOT_ACTOR_ID,
                Act::TakeCorrection,
                Record::Story(&culprit),
            ) {
                hold(
                    conn,
                    watch,
                    &members,
                    &format!(
                        "the gate failed and Autopilot may not correct the Story: {refusal:#}"
                    ),
                    &mut notices,
                )?;
                return Ok(notices);
            }
            close(port, watch)?;
            let survivors: Vec<&Member> = members.iter().filter(|m| m.id != culprit).collect();
            let culprit = members.iter().find(|m| m.id == culprit);
            let note = format!("its Merge gate went red and traced to one Story: {evidence}");
            replace(conn, watch, &members, culprit, &verdict, evidence, &note)?;
            if let Some(culprit) = culprit {
                notices.push(Notice::new(&watch.project_id, "story", &culprit.id));
            }
            reland(conn, port, watch, &[survivors], &mut notices)?;
        }
        Red::Split => {
            close(port, watch)?;
            let note =
                "its Merge gate went red and traced to no one Story: the Batch split in half"
                    .to_string();
            replace(conn, watch, &members, None, &verdict, evidence, &note)?;
            let all: Vec<&Member> = members.iter().collect();
            let (first, second) = all.split_at(all.len().div_ceil(2));
            reland(
                conn,
                port,
                watch,
                &[first.to_vec(), second.to_vec()],
                &mut notices,
            )?;
        }
    }
    Ok(notices)
}

fn landing_members(conn: &Connection, batch_id: &str) -> Result<Vec<Member>, String> {
    let ids: Vec<(String, String)> = conn
        .prepare(
            "SELECT s.id, s.key FROM batch_stories bs JOIN stories s ON s.id = bs.story_id \
             WHERE bs.batch_id = ?1 AND s.state = 'landing' ORDER BY bs.position",
        )
        .map_err(e_string)?
        .query_map(params![batch_id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(e_string)?
        .collect::<Result<_, _>>()
        .map_err(e_string)?;
    ids.into_iter()
        .map(|(id, key)| {
            Ok(Member {
                head: handed_off_head(conn, &id).map_err(e_string)?,
                id,
                key,
            })
        })
        .collect()
}

/// The files of each Story, read only when the verdict can trace the red. A Story whose diff cannot
/// be read has no paths, which leaves the red untraced.
fn story_paths(
    conn: &Connection,
    port: &mut dyn LandingPort,
    watch: &Watch,
    members: &[Member],
    verdict: Option<&GateVerdict>,
) -> Vec<StoryPaths> {
    let traced = verdict.is_some_and(|v| v.class == GateClass::Code && !v.failing_paths.is_empty());
    let base: Option<String> = conn
        .query_row(
            "SELECT base_branch FROM landings WHERE id = ?1",
            params![watch.landing_id],
            |r| r.get(0),
        )
        .ok();
    members
        .iter()
        .map(|m| {
            let paths = match (&base, &m.head, traced) {
                (Some(base), Some(head), true) => port
                    .story_paths(&watch.repo, base, head)
                    .unwrap_or_else(|e| {
                        eprintln!("autopilot: could not read the files of {}: {e}", m.key);
                        Vec::new()
                    }),
                _ => Vec::new(),
            };
            StoryPaths {
                story_id: m.id.clone(),
                paths,
            }
        })
        .collect()
}

fn close(port: &mut dyn LandingPort, watch: &Watch) -> Result<(), String> {
    port.close_request(watch.forge, &watch.repo, &watch.branch)
        .map_err(|e| format!("the request of {} was not closed: {e}", watch.branch))
}

/// Hold the Batch: the Landing carries the reason, which lists its Stories in the Needs you list.
fn hold(
    conn: &Connection,
    watch: &Watch,
    members: &[Member],
    reason: &str,
    notices: &mut Notices,
) -> Result<(), String> {
    let at = now_rfc3339();
    conn.execute(
        "UPDATE batches SET state = 'held', closed_at = ?1, note = ?2 WHERE id = ?3",
        params![at, reason, watch.batch_id],
    )
    .map_err(e_string)?;
    conn.execute(
        "UPDATE landings SET note = ?1, updated_at = ?2 WHERE id = ?3",
        params![reason, at, watch.landing_id],
    )
    .map_err(e_string)?;
    for member in members {
        notices.push(Notice::new(&watch.project_id, "story", &member.id));
    }
    Ok(())
}

/// One transaction: the Batch is `replaced`, its Landing `closed`, every Story is In review again,
/// and the removed Story takes its Correction. Its third escalates it, and it stays In review.
fn replace(
    conn: &mut Connection,
    watch: &Watch,
    members: &[Member],
    culprit: Option<&Member>,
    verdict: &Option<GateVerdict>,
    evidence: &str,
    note: &str,
) -> Result<(), String> {
    let at = now_rfc3339();
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(e_string)?;
    for member in members {
        set_story_state_in_tx(&tx, AUTOPILOT_ACTOR_ID, &member.id, StoryState::InReview)
            .map_err(e_string)?;
    }
    tx.execute(
        "UPDATE batches SET state = 'replaced', closed_at = ?1, note = ?2 WHERE id = ?3",
        params![at, note, watch.batch_id],
    )
    .map_err(e_string)?;
    tx.execute(
        "UPDATE landings SET request_state = 'closed', updated_at = ?1 WHERE id = ?2",
        params![at, watch.landing_id],
    )
    .map_err(e_string)?;
    if let Some(culprit) = culprit {
        tx.execute(
            "DELETE FROM landing_stories WHERE story_id = ?1",
            params![culprit.id],
        )
        .map_err(e_string)?;
        correct(&tx, watch, culprit, verdict, evidence)?;
    }
    tx.commit().map_err(e_string)
}

fn correct(
    tx: &rusqlite::Transaction,
    watch: &Watch,
    culprit: &Member,
    verdict: &Option<GateVerdict>,
    evidence: &str,
) -> Result<(), String> {
    let paths = verdict
        .as_ref()
        .filter(|v| !v.failing_paths.is_empty())
        .map(|v| format!(" Failing files: {}.", v.failing_paths.join(", ")))
        .unwrap_or_default();
    let text = format!(
        "The Merge gate of its Batch went red and traced to this Story: {evidence}.{paths}"
    );
    append_correction(
        tx,
        AUTOPILOT_ACTOR_ID,
        &culprit.id,
        culprit.head.as_deref(),
        &text,
    )
    .map_err(e_string)?;
    let count = correction_count(tx, &culprit.id).map_err(e_string)?;
    let epic_id: String = tx
        .query_row(
            "SELECT epic_id FROM stories WHERE id = ?1",
            params![culprit.id],
            |r| r.get(0),
        )
        .map_err(e_string)?;
    let escalates = count >= ESCALATION_CORRECTIONS;
    let label = if escalates {
        format!("{} escalated after {count} corrections", culprit.key)
    } else {
        format!("{} was sent back for correction {count}", culprit.key)
    };
    if !escalates {
        crate::domain::review::close_review_in_tx(
            tx,
            &culprit.id,
            AUTOPILOT_ACTOR_ID,
            "changes_requested",
            None,
            Some(&text),
        )
        .map_err(e_string)?;
        set_story_state_in_tx(tx, AUTOPILOT_ACTOR_ID, &culprit.id, StoryState::Running)
            .map_err(e_string)?;
    }
    record_event(
        tx,
        &watch.project_id,
        "story",
        &culprit.id,
        EventScope {
            story_id: Some(&culprit.id),
            epic_id: Some(&epic_id),
        },
        AUTOPILOT_ACTOR_ID,
        if escalates {
            "story.escalated"
        } else {
            "story.corrected"
        },
        &serde_json::json!({ "corrections": count, "label": label }),
        &now_rfc3339(),
    )
    .map_err(e_string)?;
    Ok(())
}

/// Each non-empty group becomes a `relanding` Batch and lands at once as its own Landing.
fn reland(
    conn: &mut Connection,
    port: &mut dyn LandingPort,
    watch: &Watch,
    groups: &[Vec<&Member>],
    notices: &mut Notices,
) -> Result<(), String> {
    let mut failures = Vec::new();
    for group in groups.iter().filter(|g| !g.is_empty()) {
        let id = new_id();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(e_string)?;
        tx.execute(
            "INSERT INTO batches (id, project_id, state, opened_at) VALUES (?1, ?2, 'relanding', ?3)",
            params![id, watch.project_id, now_rfc3339()],
        )
        .map_err(e_string)?;
        for (position, member) in group.iter().enumerate() {
            tx.execute(
                "INSERT INTO batch_stories (batch_id, story_id, position) VALUES (?1, ?2, ?3)",
                params![id, member.id, position as i64],
            )
            .map_err(e_string)?;
        }
        tx.commit().map_err(e_string)?;
        match land_batch(conn, port, &id) {
            Ok(written) => notices.extend(written),
            Err(e) => {
                if let Err(f) = fail_batch(conn, &id, &e) {
                    eprintln!("autopilot: could not fail Batch {id}: {f}");
                }
                failures.push(e);
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}
