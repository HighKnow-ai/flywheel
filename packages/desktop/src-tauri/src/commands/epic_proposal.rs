//! The Epic Proposal command surface (#2116): the view's read model, the two decisions (Accept, Send
//! back to Shaping), and the per-Story choice on an exception card. Every handler stamps the local
//! human actor server-side and emits `board:changed` after a mutation; the core refuses any other
//! actor (`domain::epic_proposal`).

use crate::AppHandle;
use tauri::State;

use super::{emit_change, validate_text, MAX_PROSE_LEN};
use crate::state::AppState;
use flywheel_core::domain::epic_proposal as proposal;

/// The Epic Proposal of `epic_id`, or `None` when the Epic waits for no decision.
#[tauri::command]
pub fn epic_proposal_get(
    state: State<AppState>,
    epic_id: String,
) -> Result<Option<proposal::EpicProposalView>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    proposal::epic_proposal(&conn, &epic_id).map_err(|e| format!("{e:#}"))
}

/// Every Epic Proposal that waits for a decision, oldest first.
#[tauri::command]
pub fn epic_proposals_waiting(
    state: State<AppState>,
) -> Result<Vec<proposal::WaitingEpicProposal>, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    proposal::waiting_epic_proposals(&conn).map_err(|e| format!("{e:#}"))
}

/// The Developer hands Stages 2 and 3 of the Epic to Autopilot (ADR 55). Autopilot's tick then shapes it.
#[tauri::command]
pub fn epic_hand_to_autopilot(
    state: State<AppState>,
    app: AppHandle,
    epic_id: String,
) -> Result<(), String> {
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    flywheel_core::domain::unattended_shaping::hand_over(&mut conn, &actor_id, &epic_id)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "epics", &epic_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "epic", Some(&epic_id));
    Ok(())
}

/// Shaping hands the Epic to the Developer.
#[tauri::command]
pub fn epic_proposal_submit(
    state: State<AppState>,
    app: AppHandle,
    epic_id: String,
) -> Result<(), String> {
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    proposal::submit_epic_proposal(&mut conn, &actor_id, &epic_id).map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "epics", &epic_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "epic", Some(&epic_id));
    Ok(())
}

/// Accept: one grant, the Epic Ready, its Stories Ready.
#[tauri::command]
pub fn epic_proposal_accept(
    state: State<AppState>,
    app: AppHandle,
    epic_id: String,
) -> Result<proposal::Accepted, String> {
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    let accepted = proposal::accept_epic_proposal(&mut conn, &actor_id, &epic_id)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "epics", &epic_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "epic", Some(&epic_id));
    Ok(accepted)
}

/// Send back to Shaping, with the required note.
#[tauri::command]
pub fn epic_proposal_send_back(
    state: State<AppState>,
    app: AppHandle,
    epic_id: String,
    note: String,
) -> Result<(), String> {
    validate_text("note", &note, MAX_PROSE_LEN)?;
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    proposal::send_back_epic_proposal(&mut conn, &actor_id, &epic_id, &note)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "epics", &epic_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "epic", Some(&epic_id));
    Ok(())
}

/// Settle one Story's exception card: `owner`, `shaping`, or `None` to clear it.
#[tauri::command]
pub fn epic_proposal_choose(
    state: State<AppState>,
    app: AppHandle,
    story_id: String,
    choice: Option<String>,
) -> Result<(), String> {
    let choice = choice
        .as_deref()
        .map(proposal::ProposalChoice::parse)
        .transpose()
        .map_err(|e| format!("{e:#}"))?;
    let mut conn = state.db.lock().map_err(|e| e.to_string())?;
    let actor_id =
        flywheel_core::domain::actor::local_human_actor_id(&conn).map_err(|e| e.to_string())?;
    proposal::choose_for_story(&mut conn, &actor_id, &story_id, choice)
        .map_err(|e| format!("{e:#}"))?;
    let project_id = super::project_of(&conn, "stories", &story_id);
    drop(conn);
    emit_change(&app, project_id.as_deref(), "story", Some(&story_id));
    Ok(())
}
