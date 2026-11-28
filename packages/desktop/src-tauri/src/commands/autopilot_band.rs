//! `autopilot_band` (decision #2094, issue #2116): one project's Autopilot band as
//! `flywheel_core::query::autopilot_band` reads it. The board's band, the andon strip's Autopilot block
//! and each Epic row's "Autopilot on" all read it. A read: no mutation, no emit, no git.

use flywheel_core::query::autopilot_band as core;
use serde::Serialize;
use tauri::State;

use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandStoryDto {
    pub story_id: String,
    pub key: String,
    pub title: String,
}

impl From<core::BandStory> for BandStoryDto {
    fn from(s: core::BandStory) -> Self {
        Self {
            story_id: s.story_id,
            key: s.key,
            title: s.title,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandRunningDto {
    pub story: BandStoryDto,
    pub session_id: String,
    pub started_at: String,
    pub doing_task_title: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandFormingDto {
    pub batch_id: String,
    pub opened_at: String,
    pub closes_at: String,
    pub size: usize,
    pub stories: Vec<BandStoryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandGateDto {
    pub batch_id: String,
    /// `landing`, `relanding` or `held`.
    pub state: String,
    pub started_at: String,
    pub expected_minutes: i64,
    pub gate_reruns: i64,
    pub request_url: Option<String>,
    pub note: Option<String>,
    pub stories: Vec<BandStoryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandReturnedDto {
    pub story: BandStoryDto,
    pub corrections: i64,
    pub of: i64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandEpicDto {
    pub epic_id: String,
    pub key: String,
    pub title: String,
    pub granted_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BandLandedDto {
    pub stories: i64,
    pub batches: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutopilotBandDto {
    pub paused: bool,
    pub session_cap: usize,
    pub epics: Vec<BandEpicDto>,
    pub running: Vec<BandRunningDto>,
    pub forming: Option<BandFormingDto>,
    pub gate: Option<BandGateDto>,
    pub returned: Vec<BandReturnedDto>,
    pub landed_today: BandLandedDto,
}

fn stories(list: Vec<core::BandStory>) -> Vec<BandStoryDto> {
    list.into_iter().map(Into::into).collect()
}

impl From<core::AutopilotBand> for AutopilotBandDto {
    fn from(band: core::AutopilotBand) -> Self {
        Self {
            paused: band.paused,
            session_cap: band.session_cap,
            epics: band
                .epics
                .into_iter()
                .map(|e| BandEpicDto {
                    epic_id: e.epic_id,
                    key: e.key,
                    title: e.title,
                    granted_at: e.granted_at,
                })
                .collect(),
            running: band
                .running
                .into_iter()
                .map(|r| BandRunningDto {
                    story: r.story.into(),
                    session_id: r.session_id,
                    started_at: r.started_at,
                    doing_task_title: r.doing_task_title,
                })
                .collect(),
            forming: band.forming.map(|f| BandFormingDto {
                batch_id: f.batch_id,
                opened_at: f.opened_at,
                closes_at: f.closes_at,
                size: f.size,
                stories: stories(f.stories),
            }),
            gate: band.gate.map(|g| BandGateDto {
                batch_id: g.batch_id,
                state: g.state,
                started_at: g.started_at,
                expected_minutes: g.expected_minutes,
                gate_reruns: g.gate_reruns,
                request_url: g.request_url,
                note: g.note,
                stories: stories(g.stories),
            }),
            returned: band
                .returned
                .into_iter()
                .map(|r| BandReturnedDto {
                    story: r.story.into(),
                    corrections: r.corrections,
                    of: r.of,
                    reason: r.reason,
                })
                .collect(),
            landed_today: BandLandedDto {
                stories: band.landed_today.stories,
                batches: band.landed_today.batches,
            },
        }
    }
}

/// The project's Autopilot band. Read-only, database only, so it takes the board lock and lets go at
/// once.
#[tauri::command]
pub fn autopilot_band(
    state: State<AppState>,
    project_id: String,
) -> Result<AutopilotBandDto, String> {
    let conn = state.db.lock().map_err(|e| e.to_string())?;
    let band = core::autopilot_band(&conn, &project_id, &flywheel_core::timestamp::now_rfc3339())
        .map_err(|e| format!("{e:#}"))?;
    Ok(band.into())
}
