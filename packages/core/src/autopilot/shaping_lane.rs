//! Shaping's Risk lane guess (decision #2098): a Story's lane, guessed from the paths its text and
//! criteria name, through the project's lane command. The landing check reads the real diff later and
//! replaces the guess.
//!
//! The command runs a process, so a tick takes [`candidates`] under the board lock, calls
//! [`read_guesses`] with the lock free, and takes the lock again for [`store_guesses`]. A project
//! whose command cannot classify paths, and a Story that names none, keep no guess. A refused read
//! is remembered with the Story's text, so the command is asked again only when the text changes.

use std::path::Path;

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use super::batch::{LandingPort, LaneRead};
use crate::domain::story_lane::{one_way_path, record_shaping_lane, with_one_way_rule};
use crate::notice::{Notice, Notices};

/// The most paths one guess carries.
const MAX_PATHS: usize = 40;
/// Extensions that make a bare name a path (`Cargo.toml`).
const FILE_EXTENSIONS: [&str; 11] = [
    "toml", "json", "lock", "yml", "yaml", "sql", "sh", "rs", "ts", "tsx", "md",
];

/// A Story in Shaping or Ready with no lane yet, in a project with a lane command, that names paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub story_id: String,
    pub project_id: String,
    pub repo: String,
    pub command: String,
    pub paths: Vec<String>,
    text: String,
}

/// The paths a text names: words with a `/`, or a bare file name with a known extension, in the order
/// they appear and without repeats. A URL is no path.
pub fn named_paths(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let word = word.trim_matches(|c: char| {
            matches!(
                c,
                '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | ':' | '<' | '>'
            )
        });
        let word = word.trim_end_matches('.');
        let word = word.strip_prefix("./").unwrap_or(word);
        if word.is_empty() || word.contains("://") || word.starts_with('-') || word.starts_with('/')
        {
            continue;
        }
        let characters_ok = word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '*' | '@'));
        let named = word.contains('/')
            || word
                .rsplit_once('.')
                .is_some_and(|(stem, ext)| !stem.is_empty() && FILE_EXTENSIONS.contains(&ext));
        if characters_ok && named && !found.iter().any(|f| f == word) && found.len() < MAX_PATHS {
            found.push(word.to_string());
        }
    }
    found
}

pub fn candidates(conn: &Connection) -> anyhow::Result<Vec<Candidate>> {
    let rows: Vec<(String, String, String, String, String, Option<String>)> = conn
        .prepare(
            "SELECT s.id, s.project_id, p.repo_path, p.lane_command, s.title, s.description \
             FROM stories s JOIN projects p ON p.id = s.project_id \
             WHERE s.state IN ('shaping', 'ready') AND p.status = 'active' \
               AND p.lane_command IS NOT NULL \
               AND NOT EXISTS (SELECT 1 FROM story_lanes l WHERE l.story_id = s.id) \
             ORDER BY s.project_id, s.id",
        )?
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<Result<_, _>>()
        .context("failed to read the Stories to guess")?;
    let mut out = Vec::new();
    for (story_id, project_id, repo, command, title, description) in rows {
        let mut text = format!("{title}\n{}", description.unwrap_or_default());
        let mut stmt =
            conn.prepare("SELECT statement FROM acceptance_criteria WHERE story_id = ?1")?;
        for statement in stmt.query_map(params![story_id], |r| r.get::<_, String>(0))? {
            text.push('\n');
            text.push_str(&statement?);
        }
        let paths = named_paths(&text);
        let asked: Option<String> = conn
            .query_row(
                "SELECT asked_text FROM shaping_lane_asked WHERE story_id = ?1",
                params![story_id],
                |r| r.get(0),
            )
            .optional()?;
        if !paths.is_empty() && asked.as_deref() != Some(text.as_str()) {
            out.push(Candidate {
                story_id,
                project_id,
                repo,
                command,
                paths,
                text,
            });
        }
    }
    Ok(out)
}

/// Ask the port about each candidate. The board lock must be free. A refused read is no guess, and
/// comes back as `None` so [`store_guesses`] remembers it.
pub fn read_guesses(
    port: &mut dyn LandingPort,
    candidates: Vec<Candidate>,
) -> Vec<(Candidate, Option<LaneRead>)> {
    candidates
        .into_iter()
        .map(|c| {
            let read = port
                .read_paths_lane(Path::new(&c.repo), &c.command, &c.paths)
                .ok()
                .map(|read| {
                    let (lane, rule) =
                        with_one_way_rule(read.lane, read.rule, one_way_path(&c.paths));
                    LaneRead { lane, rule }
                });
            (c, read)
        })
        .collect()
}

pub fn store_guesses(conn: &mut Connection, reads: Vec<(Candidate, Option<LaneRead>)>) -> Notices {
    let mut notices = Notices::default();
    for (candidate, read) in reads {
        let Some(read) = read else {
            if let Err(e) = conn.execute(
                "INSERT INTO shaping_lane_asked (story_id, asked_text) VALUES (?1, ?2) \
                 ON CONFLICT (story_id) DO UPDATE SET asked_text = ?2",
                params![candidate.story_id, candidate.text],
            ) {
                eprintln!(
                    "autopilot: could not remember the refused lane read of Story {}: {e:#}",
                    candidate.story_id
                );
            }
            continue;
        };
        match record_shaping_lane(conn, &candidate.story_id, read.lane, &read.rule) {
            Ok(()) => notices.push(Notice::new(
                &candidate.project_id,
                "story",
                &candidate.story_id,
            )),
            Err(e) => eprintln!(
                "autopilot: could not record the lane guess of Story {}: {e:#}",
                candidate.story_id
            ),
        }
    }
    notices
}
