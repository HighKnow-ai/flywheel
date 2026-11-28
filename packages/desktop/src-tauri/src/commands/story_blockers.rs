//! `story_blocker_add` / `story_blocker_remove` / `story_not_before_set`: what a Story waits on before a
//! Start (issue #2115). Each is the Developer's Shape act, stamped with the local human actor
//! server-side.

use crate::AppHandle;
use flywheel_core::domain::story_blockers::{self, Blocker};
use tauri::State;

use super::emit_change;
use crate::state::AppState;

/// `kind` is `story`, `epic` or `issue`; `target` is the record's id or the issue number.
fn blocker_of(kind: &str, target: &str) -> Result<Blocker, String> {
    match kind {
        "story" => Ok(Blocker::Story(target.to_string())),
        "epic" => Ok(Blocker::Epic(target.to_string())),
        "issue" => target
            .trim_start_matches('#')
            .parse()
            .map(Blocker::Issue)
            .map_err(|_| format!("{target:?} is not an issue number")),
        other => Err(format!(
            "a blocker is a story, an epic or an issue, not {other:?}"
        )),
    }
}

#[tauri::command]
pub fn story_blocker_add(
    state: State<AppState>,
    app: AppHandle,
    story_id: String,
    kind: String,
    target: String,
) -> Result<(), String> {
    let blocker = blocker_of(&kind, &target)?;
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    story_blockers::add_blocker(&mut conn, &actor_id, &story_id, &blocker)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "stories", &story_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "story", Some(&story_id));
    Ok(())
}

#[tauri::command]
pub fn story_blocker_remove(
    state: State<AppState>,
    app: AppHandle,
    story_id: String,
    kind: String,
    target: String,
) -> Result<(), String> {
    let blocker = blocker_of(&kind, &target)?;
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    story_blockers::remove_blocker(&mut conn, &actor_id, &story_id, &blocker)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "stories", &story_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "story", Some(&story_id));
    Ok(())
}

/// Set the instant before which the Story does not start (RFC 3339 with an offset), or clear it.
#[tauri::command]
pub fn story_not_before_set(
    state: State<AppState>,
    app: AppHandle,
    story_id: String,
    not_before: Option<String>,
) -> Result<(), String> {
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    story_blockers::set_not_before(&mut conn, &actor_id, &story_id, not_before.as_deref())
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "stories", &story_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "story", Some(&story_id));
    Ok(())
}
