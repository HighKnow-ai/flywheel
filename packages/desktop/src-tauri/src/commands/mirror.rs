//! The Issue mirror's settings (issue #2118, ADR 0049): whether a project copies its accepted Epics and
//! Stories to GitHub, the repository it copies to, and the forge logins of its own automation.
//!
//! The actor is resolved here, never accepted from the renderer (T-01-04). The core refuses a
//! repository that is not `owner/name` and a login with other characters, with a sentence the dialog
//! shows as it stands. The developer's own login, which the core also holds, is kept as it stands.

use flywheel_core::domain::issue_mirror::{read_settings, set_settings, MirrorSettings};
use serde::Serialize;
use tauri::State;

use super::{emit_change, ipc_error};
use crate::state::AppState;
use crate::AppHandle;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMirrorDto {
    pub enabled: bool,
    /// `owner/name`; `None` means the repository `origin` names.
    pub repo: Option<String>,
    pub automation_logins: Vec<String>,
}

impl From<MirrorSettings> for ProjectMirrorDto {
    fn from(s: MirrorSettings) -> Self {
        Self {
            enabled: s.enabled,
            repo: s.repo,
            automation_logins: s.automation_logins,
        }
    }
}

/// A project's mirror setting. Read-only.
#[tauri::command]
pub fn project_mirror_get(
    state: State<AppState>,
    project_id: String,
) -> Result<ProjectMirrorDto, String> {
    let conn = state
        .db
        .lock()
        .map_err(|e| ipc_error("project_mirror_get:lock", e))?;
    read_settings(&conn, &project_id)
        .map(Into::into)
        .map_err(|e| e.to_string())
}

/// Turn a project's mirror on or off and set what it needs. Off keeps the repository and the logins.
#[tauri::command]
pub fn project_mirror_set(
    state: State<AppState>,
    app: AppHandle,
    project_id: String,
    enabled: bool,
    repo: Option<String>,
    automation_logins: Vec<String>,
) -> Result<ProjectMirrorDto, String> {
    let mut conn = state
        .db
        .lock()
        .map_err(|e| ipc_error("project_mirror_set:lock", e))?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    let stored = read_settings(&conn, &project_id).map_err(|e| e.to_string())?;
    let settings = set_settings(
        &mut conn,
        &actor_id,
        &project_id,
        &MirrorSettings {
            enabled,
            repo,
            forge_login: stored.forge_login,
            automation_logins,
        },
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    emit_change(&app, Some(&project_id), "project", Some(&project_id));
    Ok(settings.into())
}
