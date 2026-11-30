//! Conventions (issue #2119, decision #2104): the rules Flywheel holds a project's work to, reported
//! per Story and per project, and never a block on a merge.
//!
//! There are three defaults. Onboarding calls [`discover_conventions`]: criterion ↔ Check and issue ↔
//! artefact are defaulted on, and decision ↔ test is found, on only when the repo keeps ADRs. The
//! Developer turns one off with [`set_convention_enabled`]; discovery never overwrites that choice.
//! The findings are in [`crate::domain::convention_findings`].

use std::path::Path;

use anyhow::Context;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::domain::authority::{require, Act, Record};
use crate::domain::convention_adr::{adr_folder, read_adrs};
use crate::domain::{now, record_event, EventScope};

/// A Convention Flywheel knows how to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Convention {
    /// Every acceptance criterion carries a Check.
    CriterionCheck,
    /// A Story's commits and its pull request cite its issue, and a cited issue exists.
    IssueArtefact,
    /// Each ADR names the tests that keep it, and each one exists.
    DecisionTest,
}

impl Convention {
    pub const ALL: [Convention; 3] = [
        Convention::CriterionCheck,
        Convention::IssueArtefact,
        Convention::DecisionTest,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Convention::CriterionCheck => "criterion_check",
            Convention::IssueArtefact => "issue_artefact",
            Convention::DecisionTest => "decision_test",
        }
    }

    pub fn parse(value: &str) -> anyhow::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == value)
            .with_context(|| format!("unknown Convention {value:?}"))
    }

    /// The words the onboarding report and a finding use.
    pub fn title(self) -> &'static str {
        match self {
            Convention::CriterionCheck => "criterion ↔ Check",
            Convention::IssueArtefact => "issue ↔ artefact",
            Convention::DecisionTest => "decision ↔ test",
        }
    }
}

/// A Convention a project holds, as onboarding found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectConvention {
    pub convention: Convention,
    pub enabled: bool,
}

/// An ADR that says `enforceable: false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exemption {
    pub adr: String,
    pub reason: Option<String>,
}

/// What onboarding reads: the project's Conventions, the ADR folder if it keeps one, and the ADRs
/// exempt from decision ↔ test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundConventions {
    pub conventions: Vec<ProjectConvention>,
    pub adr_folder: Option<String>,
    pub exemptions: Vec<Exemption>,
}

/// The Conventions a project holds, in [`Convention::ALL`] order.
pub fn conventions_for_project(
    conn: &Connection,
    project_id: &str,
) -> anyhow::Result<Vec<ProjectConvention>> {
    let mut stmt =
        conn.prepare("SELECT convention, enabled FROM project_conventions WHERE project_id = ?1")?;
    let rows = stmt
        .query_map(params![project_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut found = Vec::new();
    for convention in Convention::ALL {
        if let Some((_, enabled)) = rows.iter().find(|(k, _)| k == convention.as_str()) {
            found.push(ProjectConvention {
                convention,
                enabled: *enabled,
            });
        }
    }
    Ok(found)
}

/// Whether the project holds `convention` and has not turned it off.
pub fn is_active(
    conn: &Connection,
    project_id: &str,
    convention: Convention,
) -> anyhow::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT enabled FROM project_conventions WHERE project_id = ?1 AND convention = ?2",
            params![project_id, convention.as_str()],
            |r| r.get(0),
        )
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            e => Err(e),
        })?)
}

/// Find or default the project's Conventions, as onboarding does. A Convention already stored keeps
/// its switch. Decision ↔ test is stored only when the repo keeps ADRs.
pub fn discover_conventions(
    conn: &mut Connection,
    project_id: &str,
) -> anyhow::Result<FoundConventions> {
    let repo_path: String = conn
        .query_row(
            "SELECT repo_path FROM projects WHERE id = ?1",
            params![project_id],
            |r| r.get(0),
        )
        .with_context(|| format!("project {project_id:?} not found"))?;
    let repo = Path::new(&repo_path);
    let folder = adr_folder(repo);
    let tx = conn.transaction()?;
    for convention in Convention::ALL {
        if convention == Convention::DecisionTest && folder.is_none() {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO project_conventions (project_id, convention, enabled) VALUES (?1, ?2, 1)",
            params![project_id, convention.as_str()],
        )
        .context("failed to store a Convention")?;
    }
    tx.commit().context("failed to commit the Conventions")?;
    let exemptions = match &folder {
        Some(folder) => read_adrs(repo, folder)?
            .into_iter()
            .filter(|a| a.exempt)
            .map(|a| Exemption {
                adr: a.path,
                reason: a.exempt_reason,
            })
            .collect(),
        None => vec![],
    };
    Ok(FoundConventions {
        conventions: conventions_for_project(conn, project_id)?,
        adr_folder: folder,
        exemptions,
    })
}

/// Turn a Convention the project holds on or off. Developer only. Returns whether the switch changed.
pub fn set_convention_enabled(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    convention: Convention,
    enabled: bool,
) -> anyhow::Result<bool> {
    let tx = conn.transaction()?;
    require(&tx, actor_id, Act::Shape, Record::None)?;
    let changed = tx.execute(
        "UPDATE project_conventions SET enabled = ?1 WHERE project_id = ?2 AND convention = ?3 AND enabled <> ?1",
        params![enabled, project_id, convention.as_str()],
    )?;
    if changed == 0 {
        let held: bool = tx.query_row(
            "SELECT count(*) > 0 FROM project_conventions WHERE project_id = ?1 AND convention = ?2",
            params![project_id, convention.as_str()],
            |r| r.get(0),
        )?;
        anyhow::ensure!(
            held,
            "the project holds no {} Convention: run discovery first",
            convention.title()
        );
        return Ok(false);
    }
    record_event(
        &tx,
        project_id,
        "project",
        project_id,
        EventScope::default(),
        actor_id,
        if enabled {
            "project.convention_enabled"
        } else {
            "project.convention_disabled"
        },
        &serde_json::json!({
            "label": format!("{} the {} Convention", if enabled { "Turned on" } else { "Turned off" }, convention.title()),
            "convention": convention.as_str(),
        }),
        &now(),
    )?;
    tx.commit()
        .context("failed to commit the Convention switch")?;
    Ok(true)
}
