//! Field ownership for the Issue mirror (issue #2118). The board owns a mirrored issue's title, the
//! text Flywheel wrote, its open or closed state and its `flywheel:<state>` label. The forge owns its
//! comments, assignees and other labels, which Flywheel never reads or writes.
//!
//! The cold tick asks the forge for the issues changed since the last read, with the last answer's
//! ETag, so a quiet forge answers 304 and costs nothing. It compares each changed issue with
//! `mirror_synced`, what Flywheel last wrote. When a board-owned field differs, the edit is filed in
//! Triage as a Proposal, one comment says why, and the board's value is put back. The Proposal is filed
//! first, so a put-back that fails is tried again on the next tick without losing the edit.
//!
//! A read stops short of its cursor when a put-back fails, so the edit is seen again.

use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

use crate::domain::actor::system_actor;
use crate::domain::issue_mirror::{
    issue_number, marker, sent_body, split_content, synced, Kind, MirrorPacing, Pacer, Synced,
};
use crate::domain::issue_mirror_intake as intake;
use crate::domain::proposal::{file_proposal_in_tx, NewProposal, ProposalTarget, ProposalVerb};
use crate::domain::proposal_apply::SpecField;
use crate::domain::{now, record_event, EventScope};
use crate::issue_forge::{IssueForge, IssueView, MirrorTarget, Parent, Poll};
use crate::timestamp::{elapsed_between, now_rfc3339, parse_rfc3339};

/// The writes one put-back makes: a comment, the edit, a reopen or a close, a milestone and a parent.
const WRITES_PER_PUT_BACK: usize = 5;

/// What differs between the forge and what Flywheel last wrote.
#[derive(Debug, Default, PartialEq, Eq)]
struct Drift {
    title: Option<String>,
    body: Option<String>,
    /// A `flywheel:` label other than the board's, set by someone else.
    other_label: Option<String>,
    label_changed: bool,
    /// The forge closed an issue the board holds open.
    closed_on_forge: bool,
    /// The forge reopened an issue the board holds closed.
    reopened_on_forge: bool,
    /// The milestone the forge shows, when it is not the board's.
    milestone: Option<Option<String>>,
    /// The parent the forge shows, when it is not the board's.
    parent: Option<Parent>,
}

impl Drift {
    fn is_empty(&self) -> bool {
        *self == Drift::default()
    }

    fn fields(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self.title.is_some() {
            fields.push("title");
        }
        if self.body.is_some() {
            fields.push("text");
        }
        if self.label_changed {
            fields.push("state label");
        }
        if self.closed_on_forge || self.reopened_on_forge {
            fields.push("open or closed state");
        }
        if self.milestone.is_some() {
            fields.push("milestone");
        }
        if self.parent.is_some() {
            fields.push("parent");
        }
        fields
    }
}

fn plain(text: &str) -> String {
    text.replace("\r\n", "\n").trim().to_string()
}

/// `parent` is `None` for a Story whose link is not made yet, which is not checked. Otherwise it is the
/// issue the board's parent record has, if any. A forge that does not say what the parent is, is not
/// read as having none.
fn drift(issue: &IssueView, have: &Synced, record_id: &str, parent: Option<Option<u64>>) -> Drift {
    let (title, body) = split_content(&have.content);
    let mut found = Drift::default();
    if plain(&issue.title) != plain(title) {
        found.title = Some(plain(&issue.title));
    }
    let marked = issue.body.contains(&marker(record_id));
    let text = plain(&issue.body.replace(&marker(record_id), ""));
    if !marked || text != plain(body) {
        found.body = Some(text);
    }
    let ours: Vec<&String> = issue
        .labels
        .iter()
        .filter(|l| l.starts_with("flywheel:"))
        .collect();
    if ours != [&have.label] {
        found.label_changed = true;
        found.other_label = ours.into_iter().find(|l| **l != have.label).cloned();
    }
    match (issue.closed, have.closed_reason.is_some()) {
        (true, false) => found.closed_on_forge = true,
        (false, true) => found.reopened_on_forge = true,
        _ => {}
    }
    if issue.milestone != have.milestone {
        found.milestone = Some(issue.milestone.clone());
    }
    if let Some(parent) = parent {
        let expected = parent.map_or(Parent::NoParent, Parent::Issue);
        if issue.parent != Parent::Unknown && issue.parent != expected {
            found.parent = Some(issue.parent);
        }
    }
    found
}

/// The text of each `## heading` section of a mirrored body.
pub(crate) fn sections(body: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in plain(body).lines() {
        match line.strip_prefix("## ") {
            Some(heading) => out.push((heading.trim().to_string(), String::new())),
            None => {
                if let Some((_, text)) = out.last_mut() {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
    }
    for (_, text) in &mut out {
        *text = text.trim().to_string();
    }
    out
}

struct Filing {
    verb: ProposalVerb,
    target: ProposalTarget,
    payload: serde_json::Value,
}

fn github_payload(field: &str, text: &str) -> serde_json::Value {
    json!({ "source": "github", "field": field, "text": text })
}

fn filings(kind: Kind, drift: &Drift, have: &Synced) -> Vec<Filing> {
    let target = match kind {
        Kind::Epic => ProposalTarget::Epic,
        Kind::Story => ProposalTarget::Story,
    };
    let mut out = Vec::new();
    let mut amend = |payload| {
        out.push(Filing {
            verb: ProposalVerb::Amend,
            target,
            payload,
        })
    };
    if let Some(title) = &drift.title {
        amend(github_payload("title", title));
    }
    if let Some(body) = &drift.body {
        match kind {
            Kind::Story => amend(github_payload("body", body)),
            Kind::Epic => {
                let before = sections(split_content(&have.content).1);
                let after = sections(body);
                for field in SpecField::ALL {
                    let text_in = |all: &[(String, String)]| {
                        all.iter()
                            .find(|(h, _)| h == field.label())
                            .map(|(_, t)| t.clone())
                            .unwrap_or_default()
                    };
                    let text = text_in(&after);
                    if !text.is_empty() && text != text_in(&before) {
                        amend(json!({ "field": field.as_str(), "text": text }));
                    }
                }
            }
        }
    }
    if let Some(label) = &drift.other_label {
        amend(github_payload("state", label));
    }
    if let Some(milestone) = &drift.milestone {
        amend(github_payload(
            "milestone",
            milestone.as_deref().unwrap_or(""),
        ));
    }
    if let Some(parent) = &drift.parent {
        let text = match parent {
            Parent::Issue(n) => format!("#{n}"),
            _ => String::new(),
        };
        amend(github_payload("parent", &text));
    }
    if drift.reopened_on_forge {
        amend(github_payload(
            "reopened",
            "The issue was reopened on GitHub.",
        ));
    }
    if drift.closed_on_forge {
        out.push(Filing {
            verb: ProposalVerb::Retire,
            target,
            payload: json!({ "source": "github" }),
        });
    }
    out
}

/// The record behind an issue number of this project.
fn record_of(
    conn: &Connection,
    project_id: &str,
    number: u64,
) -> anyhow::Result<Option<(Kind, String, String)>> {
    for kind in [Kind::Epic, Kind::Story] {
        let sql = match kind {
            Kind::Epic => "SELECT id, id FROM epics WHERE project_id = ?1 AND issue_number = ?2",
            Kind::Story => {
                "SELECT id, epic_id FROM stories WHERE project_id = ?1 AND issue_number = ?2"
            }
        };
        let found: Option<(String, String)> = conn
            .query_row(sql, params![project_id, number as i64], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((id, epic_id)) = found {
            return Ok(Some((kind, id, epic_id)));
        }
    }
    Ok(None)
}

/// The mirrored record an issue stands for.
struct Subject {
    kind: Kind,
    record_id: String,
    epic_id: String,
    number: u64,
    /// The issue of the Epic a Story belongs to.
    parent: Option<u64>,
}

fn file_edit(
    conn: &Connection,
    project_id: &str,
    subject: &Subject,
    drift: &Drift,
    have: &Synced,
) -> anyhow::Result<usize> {
    let Subject {
        kind,
        record_id,
        epic_id,
        number,
        ..
    } = subject;
    let (kind, number) = (*kind, *number);
    let actor = system_actor(conn)?.id;
    let tx = conn.unchecked_transaction()?;
    let mut filed = 0;
    for mut filing in filings(kind, drift, have) {
        filing.payload["issue"] = json!(number);
        let repeated: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM proposals WHERE target_id = ?1 AND state = 'pending' \
             AND verb = ?2 AND payload = ?3)",
            params![record_id, filing.verb.as_str(), filing.payload.to_string()],
            |r| r.get(0),
        )?;
        if repeated {
            continue;
        }
        file_proposal_in_tx(
            &tx,
            &actor,
            &NewProposal {
                project_id,
                session_id: None,
                epic_id: Some(epic_id),
                verb: filing.verb,
                target: filing.target,
                target_id: Some(record_id),
                payload: filing.payload,
                rationale: Some(&format!(
                    "Someone edited GitHub issue #{number}. Flywheel put the board's value back."
                )),
            },
            &now(),
        )?;
        filed += 1;
    }
    if filed > 0 {
        record_event(
            &tx,
            project_id,
            kind.as_str(),
            record_id,
            EventScope {
                story_id: (kind == Kind::Story).then_some(record_id),
                epic_id: Some(epic_id),
            },
            &actor,
            "mirror.edit_filed",
            &json!({
                "label": format!("A GitHub edit to issue #{number} was put back and filed"),
                "fields": drift.fields(),
            }),
            &now(),
        )?;
    }
    tx.commit()?;
    Ok(filed)
}

fn put_back(
    forge: &dyn IssueForge,
    pacer: &mut Pacer,
    target: &MirrorTarget,
    subject: &Subject,
    drift: &Drift,
    have: &Synced,
    filed: usize,
) -> anyhow::Result<()> {
    let (number, record_id) = (subject.number, subject.record_id.as_str());
    let fields = drift.fields().join(", ");
    let filing = if filed > 0 {
        " What you changed is in Flywheel's Triage as a Proposal; once the developer accepts it, the issue follows."
    } else {
        ""
    };
    let note = format!(
        "Flywheel keeps the {fields} of this issue on its board, so it put them back.{filing} \
         Comments, assignees and other labels are yours, and Flywheel leaves them alone."
    );
    pacer.paced(|| forge.comment(target, number, &note))?;
    if drift.title.is_some() || drift.body.is_some() || drift.label_changed {
        let (title, body) = split_content(&have.content);
        let remove = drift.other_label.as_deref().unwrap_or("");
        pacer.paced(|| {
            forge.edit_issue(
                target,
                number,
                title,
                &sent_body(body, record_id),
                &have.label,
                remove,
            )
        })?;
    }
    if drift.closed_on_forge {
        pacer.paced(|| forge.reopen_issue(target, number))?;
    }
    if drift.reopened_on_forge {
        if let Some(reason) = have.closed_reason {
            pacer.paced(|| forge.close_issue(target, number, reason))?;
        }
    }
    if drift.milestone.is_some() {
        pacer.paced(|| forge.set_milestone(target, number, have.milestone.as_deref()))?;
    }
    if let Some(shown) = drift.parent {
        match (subject.parent, shown) {
            (Some(parent), _) => pacer.paced(|| forge.add_sub_issue(target, parent, number))?,
            (None, Parent::Issue(parent)) => {
                pacer.paced(|| forge.remove_sub_issue(target, parent, number))?
            }
            (None, _) => {}
        }
    }
    Ok(())
}

struct Cursor {
    etag: Option<String>,
    since: Option<String>,
    polled_at: Option<String>,
}

fn cursor(conn: &Connection, project_id: &str) -> anyhow::Result<Cursor> {
    Ok(conn
        .query_row(
            "SELECT etag, since, polled_at FROM mirror_poll WHERE project_id = ?1",
            params![project_id],
            |r| {
                Ok(Cursor {
                    etag: r.get(0)?,
                    since: r.get(1)?,
                    polled_at: r.get(2)?,
                })
            },
        )
        .optional()?
        .unwrap_or(Cursor {
            etag: None,
            since: None,
            polled_at: None,
        }))
}

fn store_cursor(
    conn: &Connection,
    project_id: &str,
    etag: Option<&str>,
    since: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO mirror_poll (project_id, etag, since, polled_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (project_id) DO UPDATE SET etag = ?2, since = ?3, polled_at = ?4",
        params![project_id, etag, since, now_rfc3339()],
    )?;
    Ok(())
}

fn due(polled_at: Option<&str>, gap: Duration) -> bool {
    let Some(last) = polled_at.and_then(parse_rfc3339) else {
        return true;
    };
    let now = parse_rfc3339(&now_rfc3339());
    now.and_then(|now| elapsed_between(last, now))
        .is_none_or(|elapsed| elapsed >= gap)
}

/// Read what changed on the forge and put back every board-owned field edited there. `Ok(true)` when
/// Proposals were filed, so the board changed.
pub(crate) fn poll_project(
    conn: &Connection,
    forge: &dyn IssueForge,
    pacer: &mut Pacer,
    pacing: MirrorPacing,
    project_id: &str,
    target: &MirrorTarget,
) -> anyhow::Result<bool> {
    let cursor = cursor(conn, project_id)?;
    if !due(cursor.polled_at.as_deref(), pacing.poll_gap) {
        return Ok(false);
    }
    let (etag, issues, more) =
        match forge.poll_issues(target, cursor.since.as_deref(), cursor.etag.as_deref())? {
            Poll::NotModified => {
                store_cursor(
                    conn,
                    project_id,
                    cursor.etag.as_deref(),
                    cursor.since.as_deref(),
                )?;
                return Ok(false);
            }
            Poll::Changed { etag, issues, more } => (etag, issues, more),
        };
    let mut filed_any = false;
    let settings = crate::domain::issue_mirror::read_settings(conn, project_id)?;
    for issue in &issues {
        crate::domain::story_blockers::note_issue_state(
            conn,
            project_id,
            issue.number,
            issue.closed,
        )?;
        let Some((kind, record_id, epic_id)) = record_of(conn, project_id, issue.number)? else {
            match intake::take_in(conn, project_id, target, &settings, issue) {
                Ok(changed) => filed_any |= changed,
                Err(e) => eprintln!(
                    "issue mirror: issue #{} was not taken in: {e:#}",
                    issue.number
                ),
            }
            continue;
        };
        let Some(have) = synced(conn, &record_id)?.filter(|h| !h.content.is_empty()) else {
            continue;
        };
        let parent = match kind {
            Kind::Story => issue_number(conn, Kind::Epic, &epic_id)?,
            Kind::Epic => None,
        };
        let checked = (kind == Kind::Epic || have.parent_linked).then_some(parent);
        let found = drift(issue, &have, &record_id, checked);
        if found.is_empty() {
            continue;
        }
        if pacer.made + WRITES_PER_PUT_BACK > pacing.max_writes {
            return Ok(filed_any);
        }
        let number = issue_number(conn, kind, &record_id)?.unwrap_or(issue.number);
        let subject = Subject {
            kind,
            record_id,
            epic_id,
            number,
            parent,
        };
        let filed = file_edit(conn, project_id, &subject, &found, &have)?;
        filed_any |= filed > 0;
        put_back(forge, pacer, target, &subject, &found, &have, filed)?;
    }
    let since = issues
        .iter()
        .map(|i| i.updated_at.as_str())
        .max()
        .or(cursor.since.as_deref());
    store_cursor(conn, project_id, etag.as_deref().filter(|_| !more), since)?;
    Ok(filed_any)
}
