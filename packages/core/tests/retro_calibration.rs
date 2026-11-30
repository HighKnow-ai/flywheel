//! The retro pass's size-calibration signal (decision 2108): Stories of one size that took clearly
//! more than Stories of a larger size file one cited Shaping constraint.

mod common;

use common::{new_story, seeded_project};
use flywheel_core::domain::actor::system_actor;
use flywheel_core::domain::proposal::pending_proposals;
use flywheel_core::domain::retro::{run_due, MIN_STORIES_PER_SIZE};
use flywheel_core::timestamp::now_rfc3339;
use rusqlite::{params, Connection};

fn sized_story(
    conn: &mut Connection,
    project_id: &str,
    human: &str,
    title: &str,
    size: &str,
    minutes: i64,
) -> String {
    let story = new_story(conn, project_id, human, title);
    conn.execute(
        "UPDATE stories SET size = ?1 WHERE id = ?2",
        params![size, story.id],
    )
    .unwrap();
    let agent = system_actor(conn).unwrap().id;
    conn.execute(
        "INSERT INTO sessions (id, story_id, project_id, actor_id, status, permission_mode, log_path, \
                               started_at, ended_at, tokens_in, tokens_out, num_turns, duration_ms) \
         VALUES (?1, ?2, ?3, ?4, 'completed', 'acceptEdits', 'log', '2026-01-01T00:00:00.000+00:00', \
                 '2026-01-01T01:00:00.000+00:00', 1000, 500, 10, ?5)",
        params![
            flywheel_core::ids::new_id(),
            story.id,
            project_id,
            agent,
            minutes * 60_000
        ],
    )
    .unwrap();
    story.key
}

fn calibration_proposals(conn: &Connection, project_id: &str) -> Vec<serde_json::Value> {
    pending_proposals(conn, project_id)
        .unwrap()
        .into_iter()
        .map(|p| p.payload)
        .filter(|p| {
            p["signature"]
                .as_str()
                .is_some_and(|s| s.starts_with("size_calibration:"))
        })
        .collect()
}

fn fill(
    conn: &mut Connection,
    project_id: &str,
    human: &str,
    size: &str,
    count: usize,
    minutes: i64,
) -> Vec<String> {
    (0..count)
        .map(|i| {
            sized_story(
                conn,
                project_id,
                human,
                &format!("{size} story {i}"),
                size,
                minutes,
            )
        })
        .collect()
}

#[test]
fn smaller_stories_that_took_clearly_more_than_larger_ones_file_one_cited_proposal() {
    let (mut conn, human, project) = seeded_project();
    let small = fill(
        &mut conn,
        &project.id,
        &human,
        "S",
        MIN_STORIES_PER_SIZE,
        90,
    );
    let medium = fill(
        &mut conn,
        &project.id,
        &human,
        "M",
        MIN_STORIES_PER_SIZE,
        30,
    );

    let passes = run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert_eq!(passes[0].proposals.len(), 1);

    let filed = calibration_proposals(&conn, &project.id);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0]["kind"], "shaping_constraint");
    assert_eq!(filed[0]["signature"], "size_calibration:S:M");
    let citations: Vec<&str> = filed[0]["citations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    for key in small.iter().chain(medium.iter()) {
        assert!(citations.contains(&key.as_str()), "{key} is cited");
    }
}

#[test]
fn an_s_or_m_size_as_long_as_l_files_a_proposal() {
    let (mut conn, human, project) = seeded_project();
    fill(
        &mut conn,
        &project.id,
        &human,
        "M",
        MIN_STORIES_PER_SIZE,
        90,
    );
    fill(
        &mut conn,
        &project.id,
        &human,
        "L",
        MIN_STORIES_PER_SIZE,
        100,
    );

    run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    let filed = calibration_proposals(&conn, &project.id);
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0]["signature"], "size_calibration:M:L");
}

#[test]
fn sizes_in_order_file_nothing() {
    let (mut conn, human, project) = seeded_project();
    fill(
        &mut conn,
        &project.id,
        &human,
        "S",
        MIN_STORIES_PER_SIZE,
        20,
    );
    fill(
        &mut conn,
        &project.id,
        &human,
        "M",
        MIN_STORIES_PER_SIZE,
        45,
    );
    fill(
        &mut conn,
        &project.id,
        &human,
        "L",
        MIN_STORIES_PER_SIZE,
        120,
    );

    run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert!(calibration_proposals(&conn, &project.id).is_empty());
}

#[test]
fn fewer_than_the_minimum_stories_of_a_size_file_nothing() {
    let (mut conn, human, project) = seeded_project();
    fill(
        &mut conn,
        &project.id,
        &human,
        "S",
        MIN_STORIES_PER_SIZE,
        90,
    );
    fill(
        &mut conn,
        &project.id,
        &human,
        "M",
        MIN_STORIES_PER_SIZE - 1,
        30,
    );

    run_due(&mut conn, &project.id, &now_rfc3339()).unwrap();
    assert!(calibration_proposals(&conn, &project.id).is_empty());
}
