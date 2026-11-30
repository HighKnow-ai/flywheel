//! The Story's issue in its commits (issue #2118). The commit-msg hook runs without the board, so
//! the mirror leaves one file per Story in the project's hooks directory, named by the Story's
//! branch key and holding its issue number. A project with the mirror off has no files.

use std::path::Path;

use rusqlite::{params, Connection};

use crate::git_hooks::{hooks_dir_for_repo, ISSUE_REFS_DIR};

/// `(lowercase Story key, issue number)` for every numbered Story of a project that mirrors.
fn story_issue_refs(conn: &Connection, project_id: &str) -> anyhow::Result<Vec<(String, u64)>> {
    conn.prepare(
        "SELECT lower(s.key), s.issue_number FROM stories s JOIN projects p ON p.id = s.project_id \
         WHERE s.project_id = ?1 AND p.mirror_enabled = 1 AND s.issue_number IS NOT NULL",
    )?
    .query_map(params![project_id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// The `Refs #N` lines of a request that lands `story_ids`, in that order: one for each Story with
/// an issue, none when the project does not mirror.
pub fn landing_refs(
    conn: &Connection,
    project_id: &str,
    story_ids: &[&str],
) -> anyhow::Result<Vec<String>> {
    let mut lines = Vec::new();
    for id in story_ids {
        let number: Option<i64> = conn.query_row(
            "SELECT CASE WHEN p.mirror_enabled = 1 THEN s.issue_number END FROM stories s \
             JOIN projects p ON p.id = s.project_id WHERE s.id = ?1 AND p.id = ?2",
            params![id, project_id],
            |r| r.get(0),
        )?;
        lines.extend(number.map(|n| format!("Refs #{n}")));
    }
    Ok(lines)
}

/// Make the files in `hooks_dir` say what the board says: one per numbered Story while the mirror
/// is on, none otherwise.
pub fn write_issue_refs(
    conn: &Connection,
    project_id: &str,
    hooks_dir: &Path,
) -> anyhow::Result<()> {
    let dir = hooks_dir.join(ISSUE_REFS_DIR);
    let refs = story_issue_refs(conn, project_id)?;
    if refs.is_empty() {
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir)?;
        }
        return Ok(());
    }
    std::fs::create_dir_all(&dir)?;
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        if !refs
            .iter()
            .any(|(key, _)| entry.file_name() == key.as_str())
        {
            std::fs::remove_file(entry.path())?;
        }
    }
    for (key, number) in refs {
        let path = dir.join(&key);
        let line = format!("{number}\n");
        if std::fs::read_to_string(&path).ok().as_deref() != Some(line.as_str()) {
            std::fs::write(path, line)?;
        }
    }
    Ok(())
}

/// [`write_issue_refs`] for a project whose commit-msg hook is installed; a project with none has
/// no commits to stamp.
pub fn sync_issue_refs(conn: &Connection, project_id: &str) -> anyhow::Result<()> {
    let hooks_dir = hooks_dir_for_repo(project_id)?;
    if hooks_dir.join("commit-msg").is_file() {
        write_issue_refs(conn, project_id, &hooks_dir)?;
    }
    Ok(())
}

/// Whether the project mirrors and the Story's issue is not made yet, so the Landing could not cite it.
pub fn issue_awaited(conn: &Connection, story_id: &str) -> anyhow::Result<bool> {
    Ok(conn.query_row(
        "SELECT p.mirror_enabled = 1 AND s.issue_number IS NULL FROM stories s \
         JOIN projects p ON p.id = s.project_id WHERE s.id = ?1",
        params![story_id],
        |r| r.get(0),
    )?)
}
