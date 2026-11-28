//! A Story's spend (decision #2109, issue #2117). Shaping puts a spend line (what the Story should
//! cost) and a spend cap (the most it may cost) on a Story. The Developer approves the cap when they
//! accept the Epic, and a Story out of Shaping keeps it.
//!
//! What a Story spent is the sum of its `spend` rows in the Run ledger. Each row is marked an
//! `estimate` (the dollars a session reports are list-price arithmetic) or `measured` (a figure that
//! reconciles to an invoice). An unattended session gets `--max-budget-usd` set to [`remaining`], and
//! a session that reports spend past the cap parks its Story: spending past the cap is a Gated
//! action, and Autopilot never spends on.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;

use crate::domain::authority::{require, Act, Record};
use crate::domain::run_ledger::recorder;
use crate::domain::session_policy::Mode;
use crate::domain::{now, record_event, EventScope};
use crate::ids::new_id;

/// How a spend figure was known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// List-price arithmetic, such as a session's reported cost. It errs high.
    Estimate,
    /// A figure that reconciles to an invoice, such as hosted job minutes.
    Measured,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Basis::Estimate => "estimate",
            Basis::Measured => "measured",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "estimate" => Some(Basis::Estimate),
            "measured" => Some(Basis::Measured),
            _ => None,
        }
    }
}

/// The spend line and cap of a Story.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorySpend {
    pub line_usd: Option<f64>,
    pub cap_usd: Option<f64>,
    /// The Developer approved the cap by accepting the Epic.
    pub cap_approved: bool,
}

/// One `spend` row of the Run ledger.
#[derive(Debug, Clone, PartialEq)]
pub struct SpendRow {
    pub id: String,
    pub source: String,
    pub amount_usd: f64,
    pub basis: Basis,
    /// What the figure came from: the session id for a session's cost.
    pub evidence_ref: Option<String>,
}

/// What a Story may still spend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Remaining {
    /// The Story has no cap.
    NoCap,
    Left(f64),
    /// The ledger already holds the whole cap or more.
    Spent {
        cap_usd: f64,
        spent_usd: f64,
    },
}

impl Remaining {
    /// The sentence a refused Start carries.
    pub fn words(self) -> Option<String> {
        match self {
            Remaining::Spent { cap_usd, spent_usd } => Some(format!(
                "the Story's spend cap of ${cap_usd:.2} is spent (${spent_usd:.2} in the ledger)"
            )),
            _ => None,
        }
    }
}

/// The largest figure a line, a cap or a row may hold.
pub const MAX_USD: f64 = 100_000.0;

fn check_amount(label: &str, usd: f64) -> anyhow::Result<()> {
    anyhow::ensure!(
        usd.is_finite() && (0.0..=MAX_USD).contains(&usd),
        "the spend {label} must be between $0 and ${MAX_USD}"
    );
    Ok(())
}

/// Set a Story's spend line and cap. Only a Story in Shaping takes them: once the Epic is accepted
/// the cap is the one the Developer approved. `None` clears one.
pub fn set_story_spend(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    line_usd: Option<f64>,
    cap_usd: Option<f64>,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    if let Some(line) = line_usd {
        check_amount("line", line)?;
    }
    if let Some(cap) = cap_usd {
        check_amount("cap", cap)?;
        anyhow::ensure!(cap > 0.0, "a spend cap must be more than $0");
    }
    if let (Some(line), Some(cap)) = (line_usd, cap_usd) {
        anyhow::ensure!(
            line <= cap,
            "the spend line (${line:.2}) is over the cap (${cap:.2})"
        );
    }
    let (project_id, epic_id, key, state): (String, String, String, String) = tx
        .query_row(
            "SELECT project_id, epic_id, key, state FROM stories WHERE id = ?1",
            params![story_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .with_context(|| format!("Story {story_id:?} not found"))?;
    anyhow::ensure!(
        state == "shaping",
        "{key} is {state}: the spend cap is set in Shaping and approved with the Epic"
    );
    let at = now();
    tx.execute(
        "UPDATE stories SET spend_line_usd = ?1, spend_cap_usd = ?2, spend_cap_approved_at = NULL, updated_at = ?3 WHERE id = ?4",
        params![line_usd, cap_usd, at, story_id],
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
        "story.spend_set",
        &serde_json::json!({
            "field": "spend", "line_usd": line_usd, "cap_usd": cap_usd,
            "label": format!("Set the spend of {key}"),
        }),
        &at,
    )?;
    tx.commit().context("failed to commit set_story_spend")?;
    Ok(())
}

pub fn story_spend(conn: &Connection, story_id: &str) -> anyhow::Result<StorySpend> {
    conn.query_row(
        "SELECT spend_line_usd, spend_cap_usd, spend_cap_approved_at IS NOT NULL FROM stories WHERE id = ?1",
        params![story_id],
        |r| {
            Ok(StorySpend {
                line_usd: r.get(0)?,
                cap_usd: r.get(1)?,
                cap_approved: r.get(2)?,
            })
        },
    )
    .with_context(|| format!("Story {story_id:?} not found"))
}

/// The Developer's Accept approves the cap of each of these Stories.
pub(crate) fn approve_caps_in_tx(tx: &Transaction, story_ids: &[String]) -> anyhow::Result<u32> {
    let at = now();
    let mut approved = 0;
    for id in story_ids {
        approved += tx.execute(
            "UPDATE stories SET spend_cap_approved_at = ?1 WHERE id = ?2 AND spend_cap_usd IS NOT NULL",
            params![at, id],
        )? as u32;
    }
    Ok(approved)
}

/// Append one `spend` row to the Run ledger and return its id.
pub fn append_spend(
    conn: &Connection,
    story_id: &str,
    source: &str,
    amount_usd: f64,
    basis: Basis,
    evidence_ref: Option<&str>,
) -> anyhow::Result<String> {
    check_amount("amount", amount_usd)?;
    let id = new_id();
    let at = now();
    conn.execute(
        "INSERT INTO run_ledger (id, subject_type, subject_id, kind, actor_id, verdict, evidence_ref, \
            started_at, recorded_at, spend_source, amount_usd, basis) \
         VALUES (?1, 'story', ?2, 'spend', ?3, 'spent', ?4, ?5, ?5, ?6, ?7, ?8)",
        params![
            id,
            story_id,
            recorder(conn)?,
            evidence_ref,
            at,
            source,
            amount_usd,
            basis.as_str()
        ],
    )
    .context("failed to append a spend row to the run ledger")?;
    Ok(id)
}

/// The `spend` rows of a Story, oldest first.
pub fn spend_rows(conn: &Connection, story_id: &str) -> anyhow::Result<Vec<SpendRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, spend_source, amount_usd, basis, evidence_ref FROM run_ledger \
         WHERE subject_type = 'story' AND subject_id = ?1 AND kind = 'spend' ORDER BY recorded_at, id",
    )?;
    let rows = stmt
        .query_map(params![story_id], |r| {
            let basis: String = r.get(3)?;
            Ok(SpendRow {
                id: r.get(0)?,
                source: r.get(1)?,
                amount_usd: r.get(2)?,
                basis: Basis::parse(&basis).unwrap_or(Basis::Estimate),
                evidence_ref: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>();
    rows.context("failed to read the Story's spend rows")
}

/// The dollars the ledger holds for a Story.
pub fn spent_usd(conn: &Connection, story_id: &str) -> anyhow::Result<f64> {
    conn.query_row(
        "SELECT COALESCE(SUM(amount_usd), 0.0) FROM run_ledger \
         WHERE subject_type = 'story' AND subject_id = ?1 AND kind = 'spend'",
        params![story_id],
        |r| r.get(0),
    )
    .context("failed to sum the Story's spend")
}

/// The cap minus what the ledger holds. A Story with no cap has none to count down.
pub fn remaining(conn: &Connection, story_id: &str) -> anyhow::Result<Remaining> {
    let Some(cap_usd) = story_spend(conn, story_id)?.cap_usd else {
        return Ok(Remaining::NoCap);
    };
    let spent_usd = spent_usd(conn, story_id)?;
    Ok(if spent_usd >= cap_usd {
        Remaining::Spent { cap_usd, spent_usd }
    } else {
        Remaining::Left(cap_usd - spent_usd)
    })
}

/// The `--max-budget-usd` of the session `run_id`: what its Story has left, for an unattended
/// session. An attended session has a Developer at the keyboard, so it gets none.
pub fn session_budget(conn: &Connection, run_id: &str) -> anyhow::Result<Option<f64>> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT mode, story_id FROM sessions WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((mode, Some(story_id))) = row else {
        return Ok(None);
    };
    if Mode::parse(&mode) != Some(Mode::Unattended) {
        return Ok(None);
    }
    Ok(match remaining(conn, &story_id)? {
        Remaining::Left(left) => Some(left),
        Remaining::NoCap | Remaining::Spent { .. } => None,
    })
}

/// Book the cost a closed session reported, once, as an estimate. An unattended session that took the
/// Story past its cap parks the Story. A session with no reported cost books nothing.
pub(crate) fn record_session_spend(tx: &Transaction, run_id: &str) -> anyhow::Result<()> {
    let row: Option<(Option<f64>, String, Option<String>)> = tx
        .query_row(
            "SELECT cost_usd, mode, story_id FROM sessions WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((Some(cost), mode, Some(story_id))) = row else {
        return Ok(());
    };
    let booked: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM run_ledger WHERE kind = 'spend' AND spend_source = 'session' AND evidence_ref = ?1)",
        params![run_id],
        |r| r.get(0),
    )?;
    if booked || !cost.is_finite() || cost < 0.0 {
        return Ok(());
    }
    append_spend(
        tx,
        &story_id,
        "session",
        cost,
        Basis::Estimate,
        Some(run_id),
    )?;
    if Mode::parse(&mode) != Some(Mode::Unattended) {
        return Ok(());
    }
    let spend = story_spend(tx, &story_id)?;
    let spent = spent_usd(tx, &story_id)?;
    if let Some(cap) = spend.cap_usd.filter(|cap| spent > *cap) {
        crate::domain::session_policy::park_story_for_spend(
            tx,
            &story_id,
            run_id,
            &format!("Spent ${spent:.2}, past the ${cap:.2} spend cap"),
        )?;
    }
    Ok(())
}
