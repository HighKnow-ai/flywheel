//! The Issue mirror's comments (issue #2118): when a mirrored record starts waiting on the developer,
//! one comment on its issue says what waits, so the forge notifies the developer. The comment is
//! sent through the same pacer as the mirror's other writes. The forge only notifies: no comment
//! is read back, acted on or put in a Context packet.
//!
//! A wait is a row of `mirror_notices`. The row is made when the record starts to wait, marked sent
//! once the comment is made, and deleted when the wait ends, so one wait comments once and the next
//! wait comments again. The text is read from the board when the comment is made.

use std::collections::HashSet;

use rusqlite::{params, Connection};

use crate::domain::issue_mirror::{issue_number, Kind, MirrorPacing, Pacer};
use crate::domain::now;
use crate::issue_forge::{IssueForge, MirrorTarget};
use crate::query::needs_you::{needs_you_waits, NeedsYouKind};

/// What a record waits on the developer for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NoticeKind {
    Stopped,
    Review,
    Proposals,
}

impl NoticeKind {
    fn as_str(self) -> &'static str {
        match self {
            NoticeKind::Stopped => "stopped",
            NoticeKind::Review => "review",
            NoticeKind::Proposals => "proposals",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [
            NoticeKind::Stopped,
            NoticeKind::Review,
            NoticeKind::Proposals,
        ]
        .into_iter()
        .find(|k| k.as_str() == value)
    }

    /// The sentence that says what waits and where.
    fn what_waits(self, conn: &Connection, kind: Kind, record_id: &str) -> anyhow::Result<String> {
        Ok(match self {
            NoticeKind::Stopped => {
                "this Story is Stopped and waits for you in Flywheel, under Needs you.".to_string()
            }
            NoticeKind::Review => {
                "this Story is In review and waits for your decision in Flywheel, under Needs you."
                    .to_string()
            }
            NoticeKind::Proposals => {
                let count = pending_proposals(conn, kind, record_id)?;
                let noun = if count == 1 {
                    "Proposal waits"
                } else {
                    "Proposals wait"
                };
                format!("{count} {noun} for triage on this Epic in Flywheel, under Needs you.")
            }
        })
    }
}

const PROPOSALS_PER_EPIC_SQL: &str = concat!(
    "SELECT p.epic_id, COUNT(*) FROM proposals p \
    WHERE p.project_id = ?1 AND p.epic_id IS NOT NULL AND ",
    crate::query::awaits_triage!(),
    " GROUP BY p.epic_id"
);

fn pending_proposals(conn: &Connection, kind: Kind, record_id: &str) -> anyhow::Result<i64> {
    anyhow::ensure!(kind == Kind::Epic, "only an Epic holds Proposals");
    let sql = format!(
        "SELECT COUNT(*) FROM proposals p WHERE p.epic_id = ?1 AND {}",
        crate::query::awaits_triage!()
    );
    Ok(conn.query_row(&sql, params![record_id], |r| r.get(0))?)
}

/// The mirrored records that wait on the developer now: a Story Stopped, a Story In review, an Epic
/// with Proposals awaiting triage.
fn waiting(
    conn: &Connection,
    project_id: &str,
) -> anyhow::Result<HashSet<(Kind, String, NoticeKind)>> {
    let mut out = HashSet::new();
    for item in needs_you_waits(conn, project_id)? {
        let kind = match item.kind {
            NeedsYouKind::Stopped => NoticeKind::Stopped,
            NeedsYouKind::Review => NoticeKind::Review,
            _ => continue,
        };
        if let (Some(id), "story") = (item.record.id, item.record.kind) {
            out.insert((Kind::Story, id, kind));
        }
    }
    let mut stmt = conn.prepare(PROPOSALS_PER_EPIC_SQL)?;
    let epics = stmt
        .query_map(params![project_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for epic in epics {
        out.insert((Kind::Epic, epic, NoticeKind::Proposals));
    }
    let mut numbered = HashSet::new();
    for (kind, id, notice) in out {
        if issue_number(conn, kind, &id)?.is_some() {
            numbered.insert((kind, id, notice));
        }
    }
    Ok(numbered)
}

/// Record the waits that began and forget the ones that ended.
fn plan(conn: &Connection, project_id: &str) -> anyhow::Result<()> {
    let waiting = waiting(conn, project_id)?;
    let known = conn
        .prepare(
            "SELECT id, record_kind, record_id, kind FROM mirror_notices WHERE project_id = ?1",
        )?
        .query_map(params![project_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, record_kind, record_id, kind) in known {
        let still = Kind::parse(&record_kind)
            .ok()
            .zip(NoticeKind::parse(&kind))
            .is_some_and(|(k, n)| waiting.contains(&(k, record_id, n)));
        if !still {
            conn.execute("DELETE FROM mirror_notices WHERE id = ?1", params![id])?;
        }
    }
    for (kind, record_id, notice) in waiting {
        conn.execute(
            "INSERT OR IGNORE INTO mirror_notices (project_id, record_kind, record_id, kind, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project_id, kind.as_str(), record_id, notice.as_str(), now()],
        )?;
    }
    Ok(())
}

/// The comment: the mention (when the project names a login), then what waits and where.
fn text(
    conn: &Connection,
    project_id: &str,
    kind: Kind,
    record_id: &str,
    notice: NoticeKind,
) -> anyhow::Result<String> {
    let login: Option<String> = conn.query_row(
        "SELECT mirror_forge_login FROM projects WHERE id = ?1",
        params![project_id],
        |r| r.get(0),
    )?;
    let mention = login.map(|l| format!("@{l} ")).unwrap_or_default();
    Ok(format!(
        "{mention}Flywheel: {}",
        notice.what_waits(conn, kind, record_id)?
    ))
}

/// Plan the project's waits, then make the comments owed, paced with the mirror's other writes. A
/// failed comment keeps its row and is made on the next tick.
pub(crate) fn comment_on_waits(
    conn: &Connection,
    forge: &dyn IssueForge,
    pacer: &mut Pacer,
    pacing: MirrorPacing,
    project_id: &str,
    target: &MirrorTarget,
) -> anyhow::Result<()> {
    plan(conn, project_id)?;
    let owed = conn
        .prepare("SELECT id, record_kind, record_id, kind FROM mirror_notices WHERE project_id = ?1 AND sent_at IS NULL ORDER BY id")?
        .query_map(params![project_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, record_kind, record_id, notice) in owed {
        if pacer.made >= pacing.max_writes {
            return Ok(());
        }
        let (kind, notice) = (
            Kind::parse(&record_kind)?,
            NoticeKind::parse(&notice)
                .ok_or_else(|| anyhow::anyhow!("{notice:?} is not a kind of comment"))?,
        );
        let Some(number) = issue_number(conn, kind, &record_id)? else {
            continue;
        };
        let body = text(conn, project_id, kind, &record_id, notice)?;
        match pacer.paced(|| forge.comment(target, number, &body)) {
            Ok(()) => {
                conn.execute(
                    "UPDATE mirror_notices SET sent_at = ?1 WHERE id = ?2",
                    params![now(), id],
                )?;
            }
            Err(e) => {
                conn.execute(
                    "UPDATE mirror_notices SET attempts = attempts + 1, last_error = ?1 WHERE id = ?2",
                    params![e.to_string(), id],
                )?;
                return Err(e.into());
            }
        }
    }
    Ok(())
}
