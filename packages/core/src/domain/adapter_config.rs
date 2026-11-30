//! A project's adapter file (issue #2119, docs/mvp-spec.md §13): `.flywheel/adapter.json` in the
//! repository points command mode at the project's adapter, and the remote says which branch is the
//! default.
//!
//! The file is version 1 and holds exactly four keys:
//!
//! ```json
//! { "version": 1, "entry": "hk adapter", "landing": "hk adapter land", "lane": "hk adapter lane" }
//! ```
//!
//! - `entry`: how to call the adapter's JSON entry, which prints its operations as JSON;
//! - `landing`: the landing command, which fills `projects.landing_command` and turns the landing
//!   mode to `command`;
//! - `lane`: the lane command, which fills `projects.lane_command`.
//!
//! Each command is one line of at most [`LANDING_COMMAND_MAX_LEN`] characters. A file that breaks any
//! rule is refused whole, with its reason, and changes nothing. A change to the file is one-way (see
//! [`crate::domain::story_lane::ONE_WAY_PATHS`]): only the Developer merges it.
//!
//! [`read_project_facts`] touches the repository and the remote and takes no connection.
//! [`apply_project_facts`] writes the board and touches neither.

use std::path::Path;

use anyhow::Context;
use rusqlite::{params, Connection};
use serde::Deserialize;

use crate::domain::authority::{require, Act, Record};
use crate::domain::landing::{
    read_settings, LandingMode, LandingSettings, LANDING_COMMAND_MAX_LEN,
};
use crate::domain::{now, record_event, EventScope};
use crate::git;

/// Where the file sits, from the repository's root.
pub const ADAPTER_FILE: &str = ".flywheel/adapter.json";

/// The one version this build reads.
pub const ADAPTER_FILE_VERSION: u32 = 1;

/// The largest file read, in bytes.
const ADAPTER_FILE_MAX_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAdapterFile {
    version: u32,
    entry: String,
    landing: String,
    lane: String,
}

/// A valid adapter file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterConfig {
    pub entry: String,
    pub landing: String,
    pub lane: String,
}

/// Read the text of an adapter file. The reason a file is refused is the `Err`.
pub fn parse_adapter_file(text: &str) -> Result<AdapterConfig, String> {
    let raw: RawAdapterFile =
        serde_json::from_str(text).map_err(|e| format!("{ADAPTER_FILE} is not valid: {e}"))?;
    if raw.version != ADAPTER_FILE_VERSION {
        return Err(format!(
            "{ADAPTER_FILE} has version {}, and this Flywheel reads version {ADAPTER_FILE_VERSION}.",
            raw.version
        ));
    }
    let command = |key: &str, value: &str| -> Result<String, String> {
        let value = value.trim();
        if value.is_empty() {
            return Err(format!("{ADAPTER_FILE}: \"{key}\" is empty."));
        }
        if value.contains('\n') || value.chars().count() > LANDING_COMMAND_MAX_LEN {
            return Err(format!(
                "{ADAPTER_FILE}: \"{key}\" must be one line of at most {LANDING_COMMAND_MAX_LEN} characters."
            ));
        }
        Ok(value.to_string())
    };
    Ok(AdapterConfig {
        entry: command("entry", &raw.entry)?,
        landing: command("landing", &raw.landing)?,
        lane: command("lane", &raw.lane)?,
    })
}

/// What the repository's adapter file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterRead {
    /// The repository has no file: the project keeps the settings it has.
    Absent,
    Found(AdapterConfig),
    /// The file is there and broken. The text says why.
    Refused(String),
}

/// What the repository and its remote say about a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFacts {
    pub adapter: AdapterRead,
    /// The branch the remote's `HEAD` names, or `None` when the repository has no remote or the remote
    /// did not answer.
    pub default_branch: Option<String>,
    /// Why the remote's default branch was not read, when the read failed.
    pub default_branch_note: Option<String>,
}

/// Read `.flywheel/adapter.json` as committed on the default branch: `origin/<default_branch>`, or
/// the local branch when the repository has no such remote branch. The working tree is never read,
/// so an edit that is not committed cannot change which commands run. A file that is a link, too
/// large or not UTF-8 is refused; a branch or a path that is not there reads as absent.
pub fn read_adapter_file(repo: &Path, default_branch: &str) -> AdapterRead {
    let remote_ref = format!("origin/{default_branch}");
    let reference = [remote_ref.as_str(), default_branch]
        .into_iter()
        .find(|r| git::rev_parse_verify(repo, &format!("{r}^{{commit}}")).unwrap_or(false));
    let Some(reference) = reference else {
        return AdapterRead::Absent;
    };
    let listing = match git::git_at(repo, &["ls-tree", "-l", reference, "--", ADAPTER_FILE]) {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(e) => return AdapterRead::Refused(format!("{ADAPTER_FILE} cannot be read: {e:#}")),
    };
    let Some(entry) = listing.lines().next() else {
        return AdapterRead::Absent;
    };
    let mut fields = entry.split('\t').next().unwrap_or("").split_whitespace();
    let (mode, kind, _sha, size) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next().and_then(|n| n.parse::<u64>().ok()),
    );
    if kind != Some("blob") || mode != Some("100644") && mode != Some("100755") {
        return AdapterRead::Refused(format!("{ADAPTER_FILE} is not a plain file."));
    }
    if size.is_none_or(|n| n > ADAPTER_FILE_MAX_BYTES) {
        return AdapterRead::Refused(format!(
            "{ADAPTER_FILE} is larger than {ADAPTER_FILE_MAX_BYTES} bytes."
        ));
    }
    let shown = git::git_at(repo, &["show", &format!("{reference}:{ADAPTER_FILE}")]);
    match shown {
        Ok(out) => match String::from_utf8(out.stdout) {
            Ok(text) => match parse_adapter_file(&text) {
                Ok(config) => AdapterRead::Found(config),
                Err(reason) => AdapterRead::Refused(reason),
            },
            Err(_) => AdapterRead::Refused(format!("{ADAPTER_FILE} is not UTF-8 text.")),
        },
        Err(e) => AdapterRead::Refused(format!("{ADAPTER_FILE} cannot be read: {e:#}")),
    }
}

/// The branch the remote's `HEAD` names, from `git ls-remote --symref <remote> HEAD`: the first line
/// reads `ref: refs/heads/<branch>\tHEAD`.
pub fn remote_default_branch(repo: &Path, remote: &str) -> anyhow::Result<Option<String>> {
    let out = git::git_at(repo, &["ls-remote", "--symref", remote, "HEAD"])?;
    Ok(parse_symref_head(&String::from_utf8_lossy(&out.stdout)))
}

fn parse_symref_head(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let rest = line.strip_prefix("ref: refs/heads/")?;
        let (branch, target) = rest.rsplit_once('\t')?;
        (target.trim() == "HEAD" && !branch.is_empty()).then(|| branch.to_string())
    })
}

/// Read the file and the remote. No connection is held, so the board lock stays free for the git call.
/// `stored_default_branch` names the branch to read the file from when the remote does not answer.
pub fn read_project_facts(repo: &Path, stored_default_branch: &str) -> ProjectFacts {
    let (default_branch, default_branch_note) = match remote_default_branch(repo, "origin") {
        Ok(branch) => (branch, None),
        Err(e) => {
            eprintln!(
                "flywheel core: the default branch of {} was not read from origin: {e:#}",
                repo.display()
            );
            (
                None,
                Some(format!(
                    "The default branch was not read from origin: {e:#}"
                )),
            )
        }
    };
    let branch = default_branch.as_deref().unwrap_or(stored_default_branch);
    ProjectFacts {
        adapter: read_adapter_file(repo, branch),
        default_branch,
        default_branch_note,
    }
}

/// What [`apply_project_facts`] wrote.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Applied {
    /// The adapter file changed the project's commands or entry.
    pub adapter_set: bool,
    /// The default branch changed.
    pub default_branch_set: bool,
    /// Why the adapter file was refused, when it was.
    pub refused: Option<String>,
}

/// Write what [`read_project_facts`] read, as `actor_id`. A refused file writes no setting, and the
/// refusal comes back in [`Applied::refused`]. A fact equal to what the project holds writes no row
/// and no event.
pub fn apply_project_facts(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    facts: &ProjectFacts,
) -> anyhow::Result<Applied> {
    require(conn, actor_id, Act::Shape, Record::None)?;
    let mut applied = Applied::default();
    match &facts.adapter {
        AdapterRead::Absent => {}
        AdapterRead::Refused(reason) => applied.refused = Some(reason.clone()),
        AdapterRead::Found(config) => {
            applied.adapter_set = set_adapter(conn, actor_id, project_id, config)?
        }
    }
    if let Some(branch) = &facts.default_branch {
        applied.default_branch_set = set_default_branch(conn, actor_id, project_id, branch)?;
    }
    Ok(applied)
}

/// Whether `config` would change the project's landing mode, landing command, lane command or entry.
pub fn adapter_differs(
    conn: &Connection,
    project_id: &str,
    config: &AdapterConfig,
) -> anyhow::Result<bool> {
    let before = read_settings(conn, project_id)?;
    let lane_before = crate::domain::story_lane::lane_command(conn, project_id)?;
    let entry_before: Option<String> = conn.query_row(
        "SELECT adapter_entry FROM projects WHERE id = ?1",
        params![project_id],
        |r| r.get(0),
    )?;
    let landing_after = LandingSettings {
        mode: LandingMode::Command,
        command: Some(config.landing.clone()),
        ..before.clone()
    };
    Ok(before != landing_after
        || lane_before.as_deref() != Some(config.lane.as_str())
        || entry_before.as_deref() != Some(config.entry.as_str()))
}

fn set_adapter(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    config: &AdapterConfig,
) -> anyhow::Result<bool> {
    if !adapter_differs(conn, project_id, config)? {
        return Ok(false);
    }
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE projects SET landing_mode = 'command', landing_command = ?1, lane_command = ?2, \
         adapter_entry = ?3 WHERE id = ?4",
        params![config.landing, config.lane, config.entry, project_id],
    )
    .context("failed to write the adapter settings")?;
    record_event(
        &tx,
        project_id,
        "project",
        project_id,
        EventScope::default(),
        actor_id,
        "project.adapter_set",
        &serde_json::json!({
            "entry": config.entry,
            "landing": config.landing,
            "lane": config.lane,
            "label": format!("Command mode points at the adapter in {ADAPTER_FILE}"),
        }),
        &now(),
    )?;
    tx.commit()
        .context("failed to commit the adapter settings")?;
    Ok(true)
}

/// Store the project's default branch: the branch a Story merges into. Returns whether it changed.
pub fn set_default_branch(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    branch: &str,
) -> anyhow::Result<bool> {
    anyhow::ensure!(
        !branch.trim().is_empty() && !branch.contains(char::is_whitespace),
        "{branch:?} is not a branch name"
    );
    let before: String = conn
        .query_row(
            "SELECT default_branch FROM projects WHERE id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .with_context(|| format!("project {project_id:?} not found"))?;
    if before == branch {
        return Ok(false);
    }
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE projects SET default_branch = ?1 WHERE id = ?2",
        params![branch, project_id],
    )?;
    record_event(
        &tx,
        project_id,
        "project",
        project_id,
        EventScope::default(),
        actor_id,
        "project.default_branch_set",
        &serde_json::json!({
            "field": "default_branch",
            "before": before,
            "after": branch,
            "label": format!("The default branch is {branch}"),
        }),
        &now(),
    )?;
    tx.commit()?;
    Ok(true)
}

/// [`read_project_facts`] then [`apply_project_facts`], for a caller that holds no lock of its own
/// (the registration on a side connection, a test).
pub fn refresh_project(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    repo: &Path,
) -> anyhow::Result<Applied> {
    let stored: String = conn
        .query_row(
            "SELECT default_branch FROM projects WHERE id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .with_context(|| format!("project {project_id:?} not found"))?;
    apply_project_facts(
        conn,
        actor_id,
        project_id,
        &read_project_facts(repo, &stored),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symref_output_names_the_branch() {
        let out = "ref: refs/heads/trunk\tHEAD\n0123abcd\tHEAD\n";
        assert_eq!(parse_symref_head(out), Some("trunk".to_string()));
        assert_eq!(parse_symref_head("0123abcd\tHEAD\n"), None);
        assert_eq!(parse_symref_head(""), None);
    }

    #[test]
    fn a_branch_with_a_slash_is_kept_whole() {
        let out = "ref: refs/heads/release/2026\tHEAD\n";
        assert_eq!(parse_symref_head(out), Some("release/2026".to_string()));
    }
}
