//! A Story's spend line and cap (#2117): the read, and the Developer's write in Shaping. The core
//! refuses a Story out of Shaping, a figure out of range and any actor but the local human.

use crate::AppHandle;
use tauri::State;

use super::emit_change;
use crate::state::AppState;
use flywheel_core::domain::story_spend as spend;

/// The line, the cap and whether Accept approved the cap.
#[tauri::command]
pub fn story_spend_get(
    state: State<AppState>,
    story_id: String,
) -> Result<spend::StorySpend, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    spend::story_spend(&conn, &story_id).map_err(|e| format!("{e:#}"))
}

/// Set the line and the cap of a Story in Shaping; `None` clears one. Setting either one takes back
/// the approval, which the Epic's Accept gives again.
#[tauri::command]
pub fn story_spend_set(
    state: State<AppState>,
    app: AppHandle,
    story_id: String,
    line_usd: Option<f64>,
    cap_usd: Option<f64>,
) -> Result<(), String> {
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    spend::set_story_spend(&mut conn, &actor_id, &story_id, line_usd, cap_usd)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "stories", &story_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "story", Some(&story_id));
    Ok(())
}
