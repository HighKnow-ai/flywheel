//! `onboarding_report` / `onboarding_accept`: the guided onboarding of a project (issue #2119, decision
//! #2092). The report is a dry run that writes nothing. Accept is the Developer's one act and applies what
//! the report listed.
//!
//! Both read the repository, the remote, the adapter's commands and the forge on a side connection, on
//! the blocking pool, so the board mutex is never held while git, a shell or the forge answers. The actor
//! is resolved here, never accepted from the renderer (T-01-04).

use flywheel_core::domain::onboarding::{
    accept_onboarding, dry_run, inputs, read_outside, Accepted, OnboardingReport, ShellProbe,
};
use flywheel_core::issue_forge::GhIssueForge;
use tauri::State;

use super::{board_path, emit_change, ipc_error, open_beside};
use crate::state::AppState;
use crate::AppHandle;

fn report_beside(path: &std::path::Path, project_id: &str) -> Result<OnboardingReport, String> {
    let conn = open_beside(path)?;
    let inputs = inputs(&conn, project_id).map_err(|e| e.to_string())?;
    let cli = flywheel_core::forge::ForgeCli::from_env();
    let outside = read_outside(&inputs, &GhIssueForge::new(&cli), &ShellProbe);
    dry_run(&conn, &inputs, &outside).map_err(|e| e.to_string())
}

/// The dry-run report of a project. Read-only.
#[tauri::command]
pub async fn onboarding_report(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<OnboardingReport, String> {
    let path = board_path(&state.db)?;
    tauri::async_runtime::spawn_blocking(move || report_beside(&path, &project_id))
        .await
        .map_err(|e| ipc_error("onboarding_report:join", e))?
}

fn accept_beside(
    path: &std::path::Path,
    project_id: &str,
    digest: &str,
) -> Result<Accepted, String> {
    let mut conn = open_beside(path)?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    let inputs = inputs(&conn, project_id).map_err(|e| e.to_string())?;
    let cli = flywheel_core::forge::ForgeCli::from_env();
    let outside = read_outside(&inputs, &GhIssueForge::new(&cli), &ShellProbe);
    accept_onboarding(
        &mut conn,
        &actor_id,
        &inputs,
        &outside,
        digest,
        &flywheel_core::domain::hook_wiring::write_hook_scripts,
    )
    .map_err(|e| e.to_string())
}

/// Accept the report whose digest the Developer saw.
#[tauri::command]
pub async fn onboarding_accept(
    state: State<'_, AppState>,
    app: AppHandle,
    project_id: String,
    digest: String,
) -> Result<Accepted, String> {
    let path = board_path(&state.db)?;
    let id = project_id.clone();
    let accepted = tauri::async_runtime::spawn_blocking(move || accept_beside(&path, &id, &digest))
        .await
        .map_err(|e| ipc_error("onboarding_accept:join", e))??;
    emit_change(&app, Some(&project_id), "project", Some(&project_id));
    Ok(accepted)
}
