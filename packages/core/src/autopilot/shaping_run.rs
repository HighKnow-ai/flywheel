//! The tick of unattended Shaping (ADR 55): for each Epic the Developer handed over, take the steps
//! that need no session, and start the session the open Stage needs. It holds the board lock for
//! database work only; the host spawns the agent with the lock free.

use std::sync::Mutex;

use rusqlite::Connection;

use crate::domain::autopilot_pause::is_paused;
use crate::domain::unattended_shaping::{advance, epics_to_advance, Advance};
use crate::notice::{Notice, Notices};

/// One pass. `start` is the host's: it starts the Epic's unattended session
/// (`unattended_shaping::begin_session`) and spawns the agent from the Epic's packet.
pub fn shaping_tick(db: &Mutex<Connection>, start: impl Fn(&str) -> Result<(), String>) -> Notices {
    let mut notices = Notices::default();
    let mut needs_session = Vec::new();
    {
        let Ok(mut conn) = db.lock() else {
            eprintln!("autopilot: the board database lock was poisoned, skipping the Shaping tick");
            return notices;
        };
        let epics = match epics_to_advance(&conn) {
            Ok(epics) => epics,
            Err(e) => {
                eprintln!("autopilot: could not read the handed-over Epics: {e:#}");
                return notices;
            }
        };
        for epic_id in epics {
            let project_id: Option<String> = conn
                .query_row(
                    "SELECT project_id FROM epics WHERE id = ?1",
                    [&epic_id],
                    |r| r.get(0),
                )
                .ok();
            let Some(project_id) = project_id else {
                continue;
            };
            if is_paused(&conn, &project_id).unwrap_or(true) {
                continue;
            }
            match advance(&mut conn, &epic_id) {
                Ok(Advance::NeedsSession) => needs_session.push((project_id, epic_id)),
                Ok(Advance::Submitted) => notices.push(Notice::new(&project_id, "epic", &epic_id)),
                Ok(Advance::Waiting(_)) => {}
                Err(e) => {
                    eprintln!("autopilot: could not advance Shaping of Epic {epic_id}: {e:#}")
                }
            }
        }
    }
    for (project_id, epic_id) in needs_session {
        match start(&epic_id) {
            Ok(()) => notices.push(Notice::new(&project_id, "epic", &epic_id)),
            Err(reason) => {
                eprintln!("autopilot: could not start Shaping of Epic {epic_id}: {reason}")
            }
        }
    }
    notices
}
