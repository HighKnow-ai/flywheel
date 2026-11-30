//! The retro pass (decision 2103, ADR 47): it reads what went wrong in a project's Run ledger and
//! board since the last pass, and files at most [`MAX_PROPOSALS_PER_PASS`] learning-edge Proposals,
//! each citing the records it rests on. A Proposal is a suggestion the Developer decides in Triage;
//! the pass writes nothing else to the board and never decides one.
//!
//! The first version is deterministic: no model is called. Nine signals are read, and each one that
//! passes its threshold becomes one candidate:
//!
//! | Signal | Group by | Needs | Proposes |
//! |---|---|---|---|
//! | Correction rows | Story | 1 | a Shaping constraint |
//! | Check rows that failed or timed out | Check | 2 | a lint rule |
//! | Agent review rows that found something | verdict | 2 | a coding standard |
//! | Merge gate rows that went red | Landing | 1 | a Shaping constraint |
//! | Skip rows | reason | 1 | a navigation pointer |
//! | Stories Parked | reason | 1 | a navigation pointer |
//! | Rate-limit holds | limit type | 1 | a Shaping constraint |
//! | Convention findings | Convention | 1 | a lint rule |
//! | Story sizes that took out of order | size pair | 3 | a Shaping constraint |
//!
//! Candidates are ranked by the rows behind them, then by the newest row, then by signature. A
//! signal with a pending Proposal is passed over, and one with a decided Proposal counts only the
//! rows newer than that decision. A Convention finding is read from the repository's files as they
//! are, with no git, and has no time: a decided Proposal silences it for good.
//!
//! A pass reads the ledger from the end of the previous pass, so rows are read once. It runs weekly
//! (the first time at once, then a week after the last weekly pass; a missed week is one pass, not
//! one per week) and once for each Escalation raised after the last pass's reading, which is the
//! Story's third Correction. Weekly passes file as the system actor, Escalation passes as Autopilot.

mod calibration;

pub use calibration::MIN_STORIES_PER_SIZE;

use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::domain::actor::system_actor;
use crate::domain::authority::AUTOPILOT_ACTOR_ID;
use crate::domain::convention_findings::project_findings;
use crate::domain::proposal::{file_proposal_in_tx, NewProposal, ProposalTarget, ProposalVerb};
use crate::domain::run_ledger::ESCALATION_CORRECTIONS;
use crate::ids::new_id;
use crate::notice::{Notice, Notices};
use crate::timestamp::{elapsed_between, parse_rfc3339};

/// The most Proposals one pass files.
pub const MAX_PROPOSALS_PER_PASS: usize = 3;

/// The time between two weekly passes.
pub const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

/// The most records one Proposal cites.
const MAX_CITED_ROWS: usize = 6;

/// What raised a pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    Weekly,
    /// The run id of the third Correction of the Escalated Story.
    Escalation(String),
}

/// What one pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    pub id: String,
    pub project_id: String,
    pub trigger: Trigger,
    /// The ids of the Proposals it filed.
    pub proposals: Vec<String>,
}

struct Evidence {
    at: String,
    cites: Vec<String>,
}

struct Candidate {
    signature: String,
    kind: &'static str,
    title: String,
    summary: String,
    needs: usize,
    evidence: Vec<Evidence>,
}

/// The scheduler's job: for each project, every pass due at `now`. It holds the board lock for
/// database work only, and runs no git and no network. A project whose pass fails is logged and the
/// next one still runs.
pub fn tick(db: &Mutex<Connection>, now: &str) -> Notices {
    let mut notices = Notices::default();
    let Ok(mut conn) = db.lock() else {
        eprintln!("retro: the board database lock was poisoned, skipping this tick");
        return notices;
    };
    let projects: Vec<String> = match conn
        .prepare("SELECT id FROM projects ORDER BY created_at, id")
        .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
    {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("retro: failed to list the projects: {e:#}");
            return notices;
        }
    };
    for project_id in projects {
        match run_due(&mut conn, &project_id, now) {
            Ok(passes) => {
                for id in passes.iter().flat_map(|p| &p.proposals) {
                    notices.push(Notice::new(&project_id, "proposal", id));
                }
            }
            Err(e) => eprintln!("retro: the pass of project {project_id} failed: {e:#}"),
        }
    }
    notices
}

/// Run every pass that is due for `project_id` at `now`: the weekly one, then one Escalation's. The
/// first pass reads the whole ledger, so it covers every Escalation already raised.
pub fn run_due(conn: &mut Connection, project_id: &str, now: &str) -> anyhow::Result<Vec<Pass>> {
    let mut passes = Vec::new();
    if weekly_due(conn, project_id, now)? {
        passes.push(run_pass(conn, project_id, Trigger::Weekly, now)?);
    }
    if let Some(run_id) = unread_escalation(conn, project_id)? {
        passes.push(run_pass(
            conn,
            project_id,
            Trigger::Escalation(run_id),
            now,
        )?);
    }
    Ok(passes)
}

fn weekly_due(conn: &Connection, project_id: &str, now: &str) -> anyhow::Result<bool> {
    let last: Option<String> = conn
        .query_row(
            "SELECT MAX(read_until) FROM retro_passes WHERE project_id = ?1 AND trigger = 'weekly'",
            params![project_id],
            |r| r.get(0),
        )
        .context("failed to read the last weekly retro pass")?;
    let Some(last) = last else { return Ok(true) };
    let (Some(last), Some(now)) = (parse_rfc3339(&last), parse_rfc3339(now)) else {
        return Ok(false);
    };
    Ok(elapsed_between(last, now).is_some_and(|d| d >= WEEK))
}

/// The third Correction of a Story that no pass has read yet: the oldest such. Corrections read by an
/// earlier pass raised their Escalation in that pass's window, so that pass already covered it.
fn unread_escalation(conn: &Connection, project_id: &str) -> anyhow::Result<Option<String>> {
    let read_until = last_read_until(conn, project_id)?;
    conn.query_row(
        "SELECT l.id FROM run_ledger l JOIN stories s ON s.id = l.subject_id \
         WHERE l.subject_type = 'story' AND l.kind = 'correction' AND s.project_id = ?1 \
           AND l.recorded_at > ?2 \
           AND (SELECT COUNT(*) FROM run_ledger p WHERE p.subject_type = 'story' AND p.subject_id = l.subject_id \
                  AND p.kind = 'correction' AND (p.recorded_at, p.id) <= (l.recorded_at, l.id)) = ?3 \
           AND NOT EXISTS (SELECT 1 FROM retro_passes r WHERE r.project_id = ?1 AND r.trigger_ref = l.id) \
         ORDER BY l.recorded_at, l.id LIMIT 1",
        params![project_id, read_until, ESCALATION_CORRECTIONS],
        |r| r.get(0),
    )
    .optional()
    .context("failed to look for an unread Escalation")
}

fn last_read_until(conn: &Connection, project_id: &str) -> anyhow::Result<String> {
    let last: Option<String> = conn
        .query_row(
            "SELECT MAX(read_until) FROM retro_passes WHERE project_id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .context("failed to read where the last retro pass stopped")?;
    Ok(last.unwrap_or_default())
}

fn run_pass(
    conn: &mut Connection,
    project_id: &str,
    trigger: Trigger,
    now: &str,
) -> anyhow::Result<Pass> {
    let actor = match trigger {
        Trigger::Weekly => system_actor(conn)?.id,
        Trigger::Escalation(_) => AUTOPILOT_ACTOR_ID.to_string(),
    };
    let from = last_read_until(conn, project_id)?;
    let tx = conn.transaction()?;
    let pass_id = new_id();
    let mut candidates = read_signals(&tx, project_id, &from, now)?;
    candidates.retain_mut(|c| settle(&tx, project_id, c).unwrap_or(false));
    candidates.sort_by(|a, b| {
        let newest = |c: &Candidate| c.evidence.iter().map(|e| e.at.clone()).max();
        b.evidence
            .len()
            .cmp(&a.evidence.len())
            .then_with(|| newest(b).cmp(&newest(a)))
            .then_with(|| a.signature.cmp(&b.signature))
    });
    let mut proposals = Vec::new();
    for c in candidates.into_iter().take(MAX_PROPOSALS_PER_PASS) {
        proposals.push(file_candidate(
            &tx, &actor, project_id, &pass_id, &trigger, c, now,
        )?);
    }
    let (kind, reference) = match &trigger {
        Trigger::Weekly => ("weekly", None),
        Trigger::Escalation(run) => ("escalation", Some(run.as_str())),
    };
    tx.execute(
        "INSERT INTO retro_passes (id, project_id, trigger, trigger_ref, read_from, read_until, filed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![pass_id, project_id, kind, reference, from, now, proposals.len() as i64],
    )
    .context("failed to record the retro pass")?;
    tx.commit()?;
    Ok(Pass {
        id: pass_id,
        project_id: project_id.to_string(),
        trigger,
        proposals,
    })
}

/// Apply the rules about earlier Proposals of the signal and its threshold. `false`: drop it.
fn settle(tx: &Transaction, project_id: &str, c: &mut Candidate) -> anyhow::Result<bool> {
    let (pending, decided_at): (i64, Option<String>) = tx.query_row(
        "SELECT COALESCE(SUM(state = 'pending'), 0), MAX(decided_at) FROM proposals \
         WHERE project_id = ?1 AND json_extract(payload, '$.source') = 'learning_edge' \
           AND json_extract(payload, '$.signature') = ?2",
        params![project_id, c.signature],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if pending > 0 {
        return Ok(false);
    }
    if let Some(decided) = decided_at {
        c.evidence.retain(|e| e.at > decided);
    }
    Ok(c.evidence.len() >= c.needs)
}

fn file_candidate(
    tx: &Transaction,
    actor: &str,
    project_id: &str,
    pass_id: &str,
    trigger: &Trigger,
    mut c: Candidate,
    now: &str,
) -> anyhow::Result<String> {
    c.evidence.sort_by(|a, b| b.at.cmp(&a.at));
    let mut cites = BTreeSet::new();
    let mut ordered = Vec::new();
    for e in c.evidence.iter().take(MAX_CITED_ROWS) {
        for cite in &e.cites {
            if cites.insert(cite.clone()) {
                ordered.push(cite.clone());
            }
        }
    }
    let payload = json!({
        "source": "learning_edge",
        "kind": c.kind,
        "title": c.title,
        "signature": c.signature,
        "pass_id": pass_id,
        "trigger": match trigger { Trigger::Weekly => "weekly", Trigger::Escalation(_) => "escalation" },
        "citations": ordered,
    });
    file_proposal_in_tx(
        tx,
        actor,
        &NewProposal {
            project_id,
            session_id: None,
            epic_id: None,
            verb: ProposalVerb::Create,
            target: ProposalTarget::GlossaryTerm,
            target_id: None,
            payload,
            rationale: Some(&c.summary),
        },
        now,
    )
}

struct LedgerRow {
    id: String,
    at: String,
    verdict: String,
    note: Option<String>,
    check_id: Option<String>,
    story_id: String,
    story_key: String,
    issue: Option<i64>,
}

impl LedgerRow {
    fn cites(&self) -> Vec<String> {
        let mut cites = vec![self.story_key.clone()];
        cites.extend(self.issue.map(|n| format!("#{n}")));
        cites.push(format!("run {}", self.id));
        cites
    }
}

fn story_rows(
    tx: &Transaction,
    project_id: &str,
    kind: &str,
    from: &str,
    until: &str,
) -> anyhow::Result<Vec<LedgerRow>> {
    let mut stmt = tx.prepare(
        "SELECT l.id, l.recorded_at, l.verdict, l.evidence_ref, l.check_id, s.id, s.key, s.issue_number \
         FROM run_ledger l JOIN stories s ON s.id = l.subject_id \
         WHERE l.subject_type = 'story' AND l.kind = ?2 AND s.project_id = ?1 \
           AND l.recorded_at > ?3 AND l.recorded_at <= ?4 ORDER BY l.recorded_at, l.id",
    )?;
    let rows = stmt
        .query_map(params![project_id, kind, from, until], |r| {
            Ok(LedgerRow {
                id: r.get(0)?,
                at: r.get(1)?,
                verdict: r.get(2)?,
                note: r.get(3)?,
                check_id: r.get(4)?,
                story_id: r.get(5)?,
                story_key: r.get(6)?,
                issue: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>();
    rows.with_context(|| format!("failed to read the {kind} rows of the ledger"))
}

fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Group `rows` by `key`, keeping the first-seen order of keys.
fn group<T>(rows: &[T], key: impl Fn(&T) -> String) -> Vec<(String, Vec<&T>)> {
    let mut groups: Vec<(String, Vec<&T>)> = Vec::new();
    for row in rows {
        let k = key(row);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, members)) => members.push(row),
            None => groups.push((k, vec![row])),
        }
    }
    groups
}

fn read_signals(
    tx: &Transaction,
    project_id: &str,
    from: &str,
    until: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let mut out = Vec::new();
    let evidence = |rows: &[&LedgerRow]| -> Vec<Evidence> {
        rows.iter()
            .map(|r| Evidence {
                at: r.at.clone(),
                cites: r.cites(),
            })
            .collect()
    };

    out.extend(convention_findings(tx, project_id)?);

    let corrections = story_rows(tx, project_id, "correction", from, until)?;
    for (story_id, rows) in group(&corrections, |r| r.story_id.clone()) {
        let last = rows
            .last()
            .and_then(|r| r.note.as_deref())
            .unwrap_or_default();
        out.push(Candidate {
            signature: format!("correction:{story_id}"),
            kind: "shaping_constraint",
            title: format!(
                "Constrain Shaping: {} was sent back {}",
                rows[0].story_key,
                plural(rows.len(), "time", "times")
            ),
            summary: format!(
                "{} took {} since the last pass. Last note: {}. A Shaping constraint may keep the next Story like it from needing them.",
                rows[0].story_key,
                plural(rows.len(), "Correction", "Corrections"),
                short(last)
            ),
            needs: 1,
            evidence: evidence(&rows),
        });
    }

    let checks = story_rows(tx, project_id, "check", from, until)?;
    let failed: Vec<LedgerRow> = checks
        .into_iter()
        .filter(|r| r.verdict != "passed" && r.check_id.is_some())
        .collect();
    for (check_id, rows) in group(&failed, |r| r.check_id.clone().unwrap_or_default()) {
        let command: Option<String> = tx
            .query_row(
                "SELECT command FROM checks WHERE id = ?1",
                params![check_id],
                |r| r.get(0),
            )
            .optional()?;
        let name = command.map_or_else(|| format!("Check {check_id}"), |c| short(&c));
        out.push(Candidate {
            signature: format!("check:{check_id}"),
            kind: "lint_rule",
            title: format!("Catch `{name}` before hand-off: it failed {}", plural(rows.len(), "time", "times")),
            summary: format!(
                "`{name}` failed or timed out {} since the last pass. A lint rule or an earlier run may catch it before a Story hands off.",
                plural(rows.len(), "time", "times")
            ),
            needs: 2,
            evidence: evidence(&rows),
        });
    }

    let reviews = story_rows(tx, project_id, "agent_review", from, until)?;
    let found: Vec<LedgerRow> = reviews
        .into_iter()
        .filter(|r| !matches!(r.verdict.as_str(), "passed" | "approved" | "clean"))
        .collect();
    for (verdict, rows) in group(&found, |r| r.verdict.clone()) {
        out.push(Candidate {
            signature: format!("agent_review:{verdict}"),
            kind: "coding_standard",
            title: format!("Agent reviews found “{verdict}” {}", plural(rows.len(), "time", "times")),
            summary: format!(
                "Agent reviews gave the verdict “{verdict}” {} since the last pass. A coding standard may prevent it.",
                plural(rows.len(), "time", "times")
            ),
            needs: 2,
            evidence: evidence(&rows),
        });
    }

    out.extend(red_batches(tx, project_id, from, until)?);

    let skips = story_rows(tx, project_id, "skip", from, until)?;
    for (reason, rows) in group(&skips, |r| r.note.clone().unwrap_or_default()) {
        out.push(Candidate {
            signature: format!("skip:{reason}"),
            kind: "navigation_pointer",
            title: format!("Autopilot skipped {}: {}", plural(rows.len(), "Story", "Stories"), short(&reason)),
            summary: format!(
                "Autopilot skipped a Story {} for the reason “{}”. A pointer in the standing instructions may remove it.",
                plural(rows.len(), "time", "times"),
                short(&reason)
            ),
            needs: 1,
            evidence: evidence(&rows),
        });
    }

    out.extend(parked(tx, project_id, from, until)?);
    out.extend(rate_limit_holds(tx, project_id, from, until)?);
    out.extend(calibration::size_calibration(tx, project_id, until)?);
    Ok(out)
}

fn red_batches(
    tx: &Transaction,
    project_id: &str,
    from: &str,
    until: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let mut stmt = tx.prepare(
        "SELECT l.id, l.recorded_at, l.subject_id, \
                (SELECT group_concat(s.key, ', ') FROM landing_stories ls JOIN stories s ON s.id = ls.story_id \
                  WHERE ls.landing_id = l.subject_id) \
         FROM run_ledger l JOIN landings g ON g.id = l.subject_id \
         WHERE l.subject_type = 'landing' AND l.kind = 'merge_gate' AND l.verdict = 'red' AND g.project_id = ?1 \
           AND l.recorded_at > ?2 AND l.recorded_at <= ?3 ORDER BY l.recorded_at, l.id",
    )?;
    let rows = stmt
        .query_map(params![project_id, from, until], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the red Merge gate rows")?;
    Ok(group(&rows, |r| r.2.clone())
        .into_iter()
        .map(|(landing, members)| {
            let keys = members[0].3.clone().unwrap_or_else(|| "a Batch".to_string());
            let mut cites: Vec<String> = keys.split(", ").map(str::to_string).collect();
            cites.push(format!("landing {landing}"));
            Candidate {
                signature: format!("red_batch:{landing}"),
                kind: "shaping_constraint",
                title: format!("Constrain Shaping: the Batch of {keys} went red at the Merge gate"),
                summary: format!(
                    "The Merge gate was red {} for the Batch of {keys}. A Shaping constraint may keep Stories that break each other out of one Batch.",
                    plural(members.len(), "time", "times")
                ),
                needs: 1,
                evidence: members
                    .iter()
                    .map(|m| Evidence {
                        at: m.1.clone(),
                        cites: {
                            let mut c = cites.clone();
                            c.push(format!("run {}", m.0));
                            c
                        },
                    })
                    .collect(),
            }
        })
        .collect())
}

fn parked(
    tx: &Transaction,
    project_id: &str,
    from: &str,
    until: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let mut stmt = tx.prepare(
        "SELECT key, issue_number, parked_at, COALESCE(parked_reason, '') FROM stories \
         WHERE project_id = ?1 AND parked_at > ?2 AND parked_at <= ?3 ORDER BY parked_at, id",
    )?;
    let rows = stmt
        .query_map(params![project_id, from, until], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the Parked Stories")?;
    Ok(group(&rows, |r| r.3.clone())
        .into_iter()
        .map(|(reason, members)| Candidate {
            signature: format!("parked:{reason}"),
            kind: "navigation_pointer",
            title: format!("{} Parked: {}", plural(members.len(), "Story", "Stories"), short(&reason)),
            summary: format!(
                "{} Parked for the reason “{}”. A pointer or a Shaping constraint may answer it before a Start.",
                plural(members.len(), "Story was", "Stories were"),
                short(&reason)
            ),
            needs: 1,
            evidence: members
                .iter()
                .map(|m| Evidence {
                    at: m.2.clone(),
                    cites: std::iter::once(m.0.clone())
                        .chain(m.1.map(|n| format!("#{n}")))
                        .collect(),
                })
                .collect(),
        })
        .collect())
}

/// The project-level findings of the Conventions it holds, one candidate for each Convention.
fn convention_findings(tx: &Transaction, project_id: &str) -> anyhow::Result<Vec<Candidate>> {
    let found = project_findings(tx, project_id)?;
    Ok(group(&found, |f| f.convention.as_str().to_string())
        .into_iter()
        .map(|(_, findings)| findings)
        .map(|findings| {
            let convention = findings[0].convention;
            Candidate {
            signature: format!("convention:{}", convention.as_str()),
            kind: "lint_rule",
            title: format!(
                "Keep the {} Convention: {} breach it",
                convention.title(),
                plural(findings.len(), "record", "records")
            ),
            summary: format!(
                "{} breach the “{}” Convention, for example {}: {}. A lint rule or a Check may keep it true.",
                plural(findings.len(), "record", "records"),
                convention.title(),
                findings[0].subject,
                short(&findings[0].message)
            ),
            needs: 1,
            evidence: findings
                .iter()
                .map(|f| Evidence {
                    at: String::new(),
                    cites: vec![f.subject.clone()],
                })
                .collect(),
            }
        })
        .collect())
}

fn rate_limit_holds(
    tx: &Transaction,
    project_id: &str,
    from: &str,
    until: &str,
) -> anyhow::Result<Vec<Candidate>> {
    let mut stmt = tx.prepare(
        "SELECT limit_type, status, observed_at FROM rate_limit_facts \
         WHERE project_id = ?1 AND status <> 'allowed' AND observed_at > ?2 AND observed_at <= ?3 \
         ORDER BY limit_type",
    )?;
    let rows = stmt
        .query_map(params![project_id, from, until], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("failed to read the rate-limit holds")?;
    Ok(rows
        .into_iter()
        .map(|(limit_type, status, at)| Candidate {
            signature: format!("rate_limit:{limit_type}"),
            kind: "shaping_constraint",
            title: format!("Constrain Shaping: the {limit_type} rate limit held Autopilot"),
            summary: format!(
                "The {limit_type} limit read “{status}” at {at}. Smaller or fewer concurrent Stories may stay under it."
            ),
            needs: 1,
            evidence: vec![Evidence {
                at: at.clone(),
                cites: vec![format!("rate limit {limit_type} at {at}")],
            }],
        })
        .collect())
}

/// Whether a Proposal payload is a learning-edge one: filed by this pass, never by a session.
pub fn is_learning_edge(payload: &Value) -> bool {
    payload.get("source").and_then(Value::as_str) == Some("learning_edge")
}

/// Check a learning-edge payload: a title, a kind and at least one citation.
pub fn validate_payload(payload: &Value) -> anyhow::Result<()> {
    for field in ["title", "kind", "signature"] {
        anyhow::ensure!(
            payload
                .get(field)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()),
            "a learning-edge Proposal needs `{field}`, a string"
        );
    }
    anyhow::ensure!(
        payload
            .get("citations")
            .and_then(Value::as_array)
            .is_some_and(|c| !c.is_empty() && c.iter().all(Value::is_string)),
        "a learning-edge Proposal cites the records it rests on"
    );
    Ok(())
}
