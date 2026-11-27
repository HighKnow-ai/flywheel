//! Migration 0019 keys `landings` by its own id and gives every existing Landing one Story.

use flywheel_core::db::migration_sources;
use flywheel_core::ids::new_id;
use rusqlite::{params, Connection};

const LANDING_STORIES: &str = "0019_landing_stories";

#[test]
fn every_existing_landing_becomes_a_landing_of_one_story() {
    let sources = migration_sources();
    let at = sources
        .iter()
        .position(|s| s.contains("CREATE TABLE landing_stories"))
        .unwrap_or_else(|| panic!("{LANDING_STORIES} is not registered"));
    let conn = Connection::open_in_memory().unwrap();
    for source in &sources[..at] {
        conn.execute_batch(source).unwrap();
    }
    let ts = "2026-01-01T00:00:00Z";
    let (actor, project, milestone, epic, story) =
        (new_id(), new_id(), new_id(), new_id(), new_id());
    conn.execute(
        "INSERT INTO actors (id, type, display_name, created_at) VALUES (?1, 'human', 'A', ?2)",
        params![actor, ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO projects (id, key_prefix, name, repo_path, default_branch, key_counter, status, created_by, created_at)
         VALUES (?1, 'P', 'P', '/repo', 'main', 0, 'active', ?2, ?3)",
        params![project, actor, ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO milestones (id, project_id, title, state, rank, created_by, created_at, updated_at)
         VALUES (?1, ?2, 'M', 'ready', 'a0', ?3, ?4, ?4)",
        params![milestone, project, actor, ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO epics (id, project_id, milestone_id, key, title, state, rank, created_by, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'P-E', 'E', 'ready', 'a0', ?4, ?5, ?5)",
        params![epic, project, milestone, actor, ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO stories (id, project_id, epic_id, key, title, state, rank, created_by, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'P-1', 'S', 'landing', 'a0', ?4, ?5, ?5)",
        params![story, project, epic, actor, ts],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO landings (story_id, project_id, mode, forge, branch, base_branch, head_sha, request_url, request_state, created_at, updated_at)
         VALUES (?1, ?2, 'pull_request', 'github', 'flywheel/p-1', 'main', 'abc', 'https://x/1', 'open', ?3, ?3)",
        params![story, project, ts],
    )
    .unwrap();

    conn.execute_batch(sources[at]).unwrap();

    let (landing, url, position): (String, String, i64) = conn
        .query_row(
            "SELECT l.id, l.request_url, ls.position FROM landings l JOIN landing_stories ls ON ls.landing_id = l.id WHERE ls.story_id = ?1",
            params![story],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(landing.len(), 26);
    assert_eq!(url, "https://x/1");
    assert_eq!(position, 0);
}
