//! What a Story waits on before a Start (issue #2115): its blockers and its not-before date.
//!
//! A blocker is another Story, an Epic or a mirrored issue. It holds while that Story is not
//! Merged, that Epic is not Done, or that issue is open on the mirror. The not-before date holds until
//! that instant. Adding, removing and setting them are the Developer's Shape acts; Authority refuses
//! Autopilot and every agent. Launch refuses a Start while one holds; a Resume is never refused.
//!
//! [`start_blocker`] reads the database only, so a plan may ask it for every Story.

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::authority::{require, Act, Record};
use crate::domain::{now, record_event, EventScope};
use crate::timestamp::{format_rfc3339, now_rfc3339, parse_rfc3339};

/// What a Story can wait on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocker {
    Story(String),
    Epic(String),
    /// An issue number on the project's mirror repository.
    Issue(u64),
}

impl Blocker {
    fn target(&self) -> (&'static str, Option<&str>, Option<&str>, Option<i64>) {
        match self {
            Blocker::Story(id) => ("story", Some(id), None, None),
            Blocker::Epic(id) => ("epic", None, Some(id), None),
            Blocker::Issue(number) => ("issue", None, None, Some(*number as i64)),
        }
    }
}

struct Scope {
    project_id: String,
    epic_id: String,
    key: String,
}

fn scope(conn: &Connection, story_id: &str) -> anyhow::Result<Scope> {
    conn.query_row(
        "SELECT project_id, epic_id, key FROM stories WHERE id = ?1",
        params![story_id],
        |r| {
            Ok(Scope {
                project_id: r.get(0)?,
                epic_id: r.get(1)?,
                key: r.get(2)?,
            })
        },
    )
    .optional()?
    .with_context(|| format!("Story {story_id:?} not found"))
}

fn describe(conn: &Connection, blocker: &Blocker) -> anyhow::Result<String> {
    Ok(match blocker {
        Blocker::Story(id) => {
            let key: Option<String> = conn
                .query_row("SELECT key FROM stories WHERE id = ?1", params![id], |r| {
                    r.get(0)
                })
                .optional()?;
            format!(
                "Story {}",
                key.with_context(|| format!("Story {id:?} not found"))?
            )
        }
        Blocker::Epic(id) => {
            let key: Option<String> = conn
                .query_row("SELECT key FROM epics WHERE id = ?1", params![id], |r| {
                    r.get(0)
                })
                .optional()?;
            format!(
                "Epic {}",
                key.with_context(|| format!("Epic {id:?} not found"))?
            )
        }
        Blocker::Issue(number) => format!("issue #{number}"),
    })
}

/// Make `story_id` wait on `blocker`. Adding one it already has changes nothing.
pub fn add_blocker(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    blocker: &Blocker,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::Story(story_id))?;
    let scope = scope(&tx, story_id)?;
    if let Blocker::Issue(0) = blocker {
        anyhow::bail!("an issue number starts at 1");
    }
    if matches!(blocker, Blocker::Issue(_))
        && !crate::domain::issue_mirror::read_settings(&tx, &scope.project_id)?.enabled
    {
        anyhow::bail!(
            "the Issue mirror is off for this project, so an issue blocker could never clear; turn the mirror on first"
        );
    }
    if *blocker == Blocker::Story(story_id.to_string()) {
        anyhow::bail!("a Story cannot wait on itself");
    }
    let what = describe(&tx, blocker)?;
    let (kind, blocker_story, blocker_epic, issue) = blocker.target();
    let at = now();
    let added = tx
        .execute(
            "INSERT OR IGNORE INTO story_blockers \
             (story_id, kind, blocker_story_id, blocker_epic_id, issue_number, added_by, added_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                story_id,
                kind,
                blocker_story,
                blocker_epic,
                issue,
                actor_id,
                at
            ],
        )
        .context("failed to add the blocker")?;
    if added == 1 {
        record_blocker_event(
            &tx,
            &scope,
            actor_id,
            story_id,
            "story.blocker_added",
            &what,
            &at,
        )?;
    }
    tx.commit().context("failed to commit add_blocker")
}

/// Stop `story_id` waiting on `blocker`. Removing one it does not have changes nothing.
pub fn remove_blocker(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    blocker: &Blocker,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::Story(story_id))?;
    let scope = scope(&tx, story_id)?;
    let what = describe(&tx, blocker).unwrap_or_else(|_| "a blocker".to_string());
    let (kind, blocker_story, blocker_epic, issue) = blocker.target();
    let removed = tx
        .execute(
            "DELETE FROM story_blockers WHERE story_id = ?1 AND kind = ?2 \
             AND COALESCE(blocker_story_id, blocker_epic_id, issue_number) = COALESCE(?3, ?4, ?5)",
            params![story_id, kind, blocker_story, blocker_epic, issue],
        )
        .context("failed to remove the blocker")?;
    if removed > 0 {
        record_blocker_event(
            &tx,
            &scope,
            actor_id,
            story_id,
            "story.blocker_removed",
            &what,
            &now(),
        )?;
    }
    tx.commit().context("failed to commit remove_blocker")
}

fn record_blocker_event(
    tx: &rusqlite::Transaction,
    scope: &Scope,
    actor_id: &str,
    story_id: &str,
    event_type: &str,
    what: &str,
    at: &str,
) -> anyhow::Result<()> {
    let added = event_type == "story.blocker_added";
    record_event(
        tx,
        &scope.project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&scope.epic_id),
        },
        actor_id,
        event_type,
        &serde_json::json!({
            "field": "blocker",
            "before": if added { serde_json::Value::Null } else { what.into() },
            "after": if added { what.into() } else { serde_json::Value::Null },
            "label": if added {
                format!("{} now waits on {what}", scope.key)
            } else {
                format!("{} no longer waits on {what}", scope.key)
            },
        }),
        at,
    )?;
    Ok(())
}

/// Set the instant before which `story_id` does not start, or clear it with `None`. `at` is RFC 3339
/// with an offset; it is stored in UTC.
pub fn set_not_before(
    conn: &mut Connection,
    actor_id: &str,
    story_id: &str,
    at: Option<&str>,
) -> anyhow::Result<()> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::Story(story_id))?;
    let scope = scope(&tx, story_id)?;
    let after = match at {
        Some(text) => Some(format_rfc3339(parse_rfc3339(text).with_context(|| {
            format!("{text:?} is not a date and time with an offset, such as 2026-12-01T00:00:00Z")
        })?)),
        None => None,
    };
    let before: Option<String> = tx.query_row(
        "SELECT not_before FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )?;
    if before == after {
        return Ok(());
    }
    let stamp = now();
    tx.execute(
        "UPDATE stories SET not_before = ?1, updated_at = ?2 WHERE id = ?3",
        params![after, stamp, story_id],
    )
    .context("failed to set the not-before date")?;
    let label = match &after {
        Some(date) => format!("{} does not start before {date}", scope.key),
        None => format!("{} has no not-before date", scope.key),
    };
    record_event(
        &tx,
        &scope.project_id,
        "story",
        story_id,
        EventScope {
            story_id: Some(story_id),
            epic_id: Some(&scope.epic_id),
        },
        actor_id,
        "story.not_before_set",
        &serde_json::json!({
            "field": "not_before", "before": before, "after": after, "label": label,
        }),
        &stamp,
    )?;
    tx.commit().context("failed to commit set_not_before")
}

/// The Story's blockers, in the order they were added.
pub fn blockers(conn: &Connection, story_id: &str) -> anyhow::Result<Vec<Blocker>> {
    conn.prepare(
        "SELECT kind, blocker_story_id, blocker_epic_id, issue_number FROM story_blockers \
         WHERE story_id = ?1 ORDER BY id",
    )?
    .query_map(params![story_id], |r| {
        let kind: String = r.get(0)?;
        Ok(match kind.as_str() {
            "story" => Blocker::Story(r.get(1)?),
            "epic" => Blocker::Epic(r.get(2)?),
            _ => Blocker::Issue(r.get::<_, i64>(3)? as u64),
        })
    })?
    .collect::<Result<_, _>>()
    .context("failed to read the Story's blockers")
}

/// The Story's not-before date, as stored.
pub fn not_before(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    conn.query_row(
        "SELECT not_before FROM stories WHERE id = ?1",
        params![story_id],
        |r| r.get(0),
    )
    .optional()?
    .with_context(|| format!("Story {story_id:?} not found"))
}

/// Why a Start of `story_id` must wait, or `None` when nothing holds: the first holding blocker in
/// the order added, then the not-before date. A read that fails holds, with the failure as its reason.
pub fn start_blocker(conn: &Connection, story_id: &str) -> Option<String> {
    first_holding(conn, story_id)
        .unwrap_or_else(|e| Some(format!("its blockers could not be read: {e:#}")))
}

fn first_holding(conn: &Connection, story_id: &str) -> anyhow::Result<Option<String>> {
    let project_id = scope(conn, story_id)?.project_id;
    for blocker in blockers(conn, story_id)? {
        if let Some(reason) = holds(conn, &project_id, &blocker)? {
            return Ok(Some(reason));
        }
    }
    if let Some(date) = not_before(conn, story_id)? {
        let reached = parse_rfc3339(&date)
            .zip(parse_rfc3339(&now_rfc3339()))
            .is_some_and(|(date, now)| date <= now);
        if !reached {
            return Ok(Some(format!("not before {date}")));
        }
    }
    Ok(None)
}

fn holds(conn: &Connection, project_id: &str, blocker: &Blocker) -> anyhow::Result<Option<String>> {
    let (what, state, done) = match blocker {
        Blocker::Story(id) => {
            let (key, state): (String, String) = conn.query_row(
                "SELECT key, state FROM stories WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let done = state == "merged";
            (format!("Story {key}"), state, done)
        }
        Blocker::Epic(id) => {
            let (key, state): (String, String) = conn.query_row(
                "SELECT key, state FROM epics WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let done = state == "done";
            (format!("Epic {key}"), state, done)
        }
        Blocker::Issue(number) => {
            let closed: Option<bool> = conn
                .query_row(
                    "SELECT closed FROM mirror_issue_states WHERE project_id = ?1 AND issue_number = ?2",
                    params![project_id, *number as i64],
                    |r| r.get(0),
                )
                .optional()?;
            return Ok(match closed {
                Some(true) => None,
                Some(false) => Some(format!("waits on issue #{number}: it is open")),
                None => Some(format!(
                    "waits on issue #{number}: the mirror has not read it as closed"
                )),
            });
        }
    };
    Ok((!done).then(|| {
        let need = if matches!(blocker, Blocker::Story(_)) {
            "merged"
        } else {
            "done"
        };
        format!(
            "waits on {what}: it is {}, not {need}",
            state.replace('_', " ")
        )
    }))
}

/// Record what the forge says of an issue the mirror read.
pub(crate) fn note_issue_state(
    conn: &Connection,
    project_id: &str,
    issue_number: u64,
    closed: bool,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO mirror_issue_states (project_id, issue_number, closed, read_at) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (project_id, issue_number) DO UPDATE SET closed = ?3, read_at = ?4",
        params![project_id, issue_number as i64, closed, now_rfc3339()],
    )?;
    Ok(())
}
