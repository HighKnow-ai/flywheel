//! The Run ledger (ADR 47): one append-only table of every verdict. A row names its subject (a Story
//! or a Landing), its kind, the actor, the head commit it judged, the verdict and its evidence.
//! Triggers refuse an UPDATE or a DELETE, so the only writers are the appends here and in
//! `domain::check`.
//!
//! The run of record is a query, [`run_of_record`]: the latest Check row of each of a Story's Checks
//! for the head the Story last handed off ([`handed_off_head`]). A Story's correction count is the
//! number of its Correction rows.

use anyhow::Context;
use rusqlite::{params, Connection, Row};

use crate::domain::actor::system_actor;
use crate::domain::now;
use crate::ids::new_id;

/// What a ledger row judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject<'a> {
    Story(&'a str),
    Landing(&'a str),
}

impl Subject<'_> {
    fn parts(self) -> (&'static str, String) {
        match self {
            Subject::Story(id) => ("story", id.to_string()),
            Subject::Landing(id) => ("landing", id.to_string()),
        }
    }
}

/// The kind of a ledger row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Check,
    AgentReview,
    MergeGate,
    Correction,
    Skip,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RunKind::Check => "check",
            RunKind::AgentReview => "agent_review",
            RunKind::MergeGate => "merge_gate",
            RunKind::Correction => "correction",
            RunKind::Skip => "skip",
        }
    }

    fn parse(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "check" => RunKind::Check,
            "agent_review" => RunKind::AgentReview,
            "merge_gate" => RunKind::MergeGate,
            "correction" => RunKind::Correction,
            "skip" => RunKind::Skip,
            other => anyhow::bail!("unknown ledger kind {other:?}"),
        })
    }
}

/// One row to append. `started_at` is when the judged work began; the row's `recorded_at` is `ended_at`.
#[derive(Debug, Clone)]
pub struct NewRun<'a> {
    pub subject: Subject<'a>,
    pub kind: RunKind,
    pub actor_id: &'a str,
    pub head_sha: Option<&'a str>,
    pub verdict: &'a str,
    pub evidence_ref: Option<&'a str>,
    pub started_at: &'a str,
    pub ended_at: &'a str,
    /// A Check row's Check, exit code and output tail; `None` for every other kind.
    pub check: Option<CheckEvidence<'a>>,
}

#[derive(Debug, Clone, Copy)]
pub struct CheckEvidence<'a> {
    pub check_id: &'a str,
    pub exit_code: Option<i64>,
    pub output_tail: Option<&'a str>,
}

/// A ledger row as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerRow {
    pub id: String,
    pub subject_id: String,
    pub kind: RunKind,
    pub actor_id: String,
    pub head_sha: Option<String>,
    pub verdict: String,
    pub evidence_ref: Option<String>,
    pub started_at: String,
    pub recorded_at: String,
    pub check_id: Option<String>,
    pub exit_code: Option<i64>,
    pub output_tail: Option<String>,
}

const COLUMNS: &str =
    "id, subject_id, kind, actor_id, head_sha, verdict, evidence_ref, started_at, \
                       recorded_at, check_id, exit_code, output_tail";

fn row_to_ledger(row: &Row) -> rusqlite::Result<LedgerRow> {
    let kind: String = row.get(2)?;
    Ok(LedgerRow {
        id: row.get(0)?,
        subject_id: row.get(1)?,
        kind: RunKind::parse(&kind).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, e.into())
        })?,
        actor_id: row.get(3)?,
        head_sha: row.get(4)?,
        verdict: row.get(5)?,
        evidence_ref: row.get(6)?,
        started_at: row.get(7)?,
        recorded_at: row.get(8)?,
        check_id: row.get(9)?,
        exit_code: row.get(10)?,
        output_tail: row.get(11)?,
    })
}

/// Append one row and return its run id. The ledger has no other write.
pub fn append_run(conn: &Connection, run: &NewRun) -> anyhow::Result<String> {
    let id = new_id();
    let (subject_type, subject_id) = run.subject.parts();
    conn.execute(
        "INSERT INTO run_ledger (id, subject_type, subject_id, kind, actor_id, head_sha, verdict, evidence_ref, \
            started_at, recorded_at, check_id, exit_code, output_tail) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            id,
            subject_type,
            subject_id,
            run.kind.as_str(),
            run.actor_id,
            run.head_sha,
            run.verdict,
            run.evidence_ref,
            run.started_at,
            run.ended_at,
            run.check.map(|c| c.check_id),
            run.check.and_then(|c| c.exit_code),
            run.check.and_then(|c| c.output_tail),
        ],
    )
    .context("failed to append to the run ledger")?;
    Ok(id)
}

/// Append a Correction row for `story_id`: the developer or Autopilot sent the Story back with
/// `note` as its evidence. Returns the run id.
pub fn append_correction(
    conn: &Connection,
    actor_id: &str,
    story_id: &str,
    head_sha: Option<&str>,
    note: &str,
) -> anyhow::Result<String> {
    let at = now();
    append_run(
        conn,
        &NewRun {
            subject: Subject::Story(story_id),
            kind: RunKind::Correction,
            actor_id,
            head_sha,
            verdict: "corrected",
            evidence_ref: Some(note),
            started_at: &at,
            ended_at: &at,
            check: None,
        },
    )
}

/// The number of corrections after which a Story escalates (spec §13): a third correction raises an
/// Escalation, a Needs you item.
pub const ESCALATION_CORRECTIONS: i64 = 3;

/// How many Correction rows `story_id` has.
pub fn correction_count(conn: &Connection, story_id: &str) -> anyhow::Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM run_ledger WHERE subject_type = 'story' AND subject_id = ?1 AND kind = 'correction'",
        params![story_id],
        |r| r.get(0),
    )
    .context("failed to count the Story's corrections")
}

/// The head the Story last handed off: its latest review's `head_sha`. `None` before the first
/// hand-off.
pub fn handed_off_head(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT head_sha FROM reviews WHERE story_id = ?1 ORDER BY opened_at DESC, id DESC LIMIT 1",
        params![story_id],
        |r| r.get(0),
    )
    .optional()
    .context("failed to read the Story's handed-off head")
}

/// The run of record of `story_id`: for each of its Checks, the latest Check row since the Check's
/// last edit that ran against the head the Story last handed off. With no hand-off yet, no head is
/// known and the latest row is taken whatever its head. A Check with no run for that head has no row
/// here: it reads stale or not run (ADR 0012).
pub fn run_of_record(conn: &Connection, story_id: &str) -> anyhow::Result<Vec<LedgerRow>> {
    let head = handed_off_head(conn, story_id)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM run_ledger l WHERE l.id IN ( \
            SELECT (SELECT r.id FROM run_ledger r WHERE r.check_id = k.id AND r.kind = 'check' \
                        AND r.started_at >= k.updated_at AND (?2 IS NULL OR r.head_sha = ?2) ORDER BY r.started_at DESC, r.id DESC LIMIT 1) \
            FROM checks k JOIN acceptance_criteria c ON c.id = k.criterion_id WHERE c.story_id = ?1) \
         ORDER BY l.started_at, l.id"
    ))?;
    let rows = stmt
        .query_map(params![story_id, head], row_to_ledger)?
        .collect::<Result<Vec<_>, _>>();
    rows.context("failed to read the Story's run of record")
}

/// The system actor, which records a Check's result at hand-off.
pub(crate) fn recorder(conn: &Connection) -> anyhow::Result<String> {
    Ok(system_actor(conn)?.id)
}
