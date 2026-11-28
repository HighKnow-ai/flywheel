//! The Autopilot band's read (decision #2094): each state of the band comes from a seeded board, from
//! the database alone.

mod common;

use common::{new_story, seeded_git_project, seeded_project, with_scratch_worktree_root};
use flywheel_core::autopilot::batch::join_batch;
use flywheel_core::domain::authority::{grant_epic, withdraw_grant, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::autopilot_pause::pause_project;
use flywheel_core::domain::run_ledger::append_correction;
use flywheel_core::domain::session::start_session;
use flywheel_core::domain::story::{set_story_state, Story, StoryState};
use flywheel_core::query::autopilot_band::{autopilot_band, GATE_EXPECTED_MINUTES};
use rusqlite::Connection;

const NOW: &str = "2026-11-28T10:00:00.000+00:00";

fn in_review(conn: &Connection, story: &Story) {
    conn.execute(
        "UPDATE stories SET state = 'in_review' WHERE id = ?1",
        [&story.id],
    )
    .unwrap();
}

fn running_story(conn: &mut Connection, project_id: &str, human: &str, title: &str) -> Story {
    let story = new_story(conn, project_id, human, title);
    set_story_state(conn, human, &story.id, StoryState::Ready).unwrap();
    set_story_state(conn, human, &story.id, StoryState::Running).unwrap();
    story
}

#[test]
fn an_idle_project_has_an_empty_band() {
    let (conn, _human, project) = seeded_project();
    let band = autopilot_band(&conn, &project.id, NOW).unwrap();
    assert!(!band.paused);
    assert_eq!(band.session_cap, 4);
    assert!(band.epics.is_empty() && band.running.is_empty() && band.returned.is_empty());
    assert!(band.forming.is_none() && band.gate.is_none());
    assert_eq!(
        (band.landed_today.stories, band.landed_today.batches),
        (0, 0)
    );
}

#[test]
fn the_band_lists_the_granted_epics_until_a_grant_is_withdrawn() {
    let (mut conn, human, project) = seeded_project();
    let story = new_story(&mut conn, &project.id, &human, "A Story");
    grant_epic(&mut conn, &human, &story.epic_id).unwrap();
    let band = autopilot_band(&conn, &project.id, NOW).unwrap();
    assert_eq!(band.epics.len(), 1);
    assert_eq!(band.epics[0].epic_id, story.epic_id);

    withdraw_grant(&mut conn, &human, &story.epic_id).unwrap();
    assert!(autopilot_band(&conn, &project.id, NOW)
        .unwrap()
        .epics
        .is_empty());
}

#[test]
fn only_a_live_unattended_session_is_running() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let unattended = running_story(&mut conn, &project.id, &human, "Unattended");
        let attended = running_story(&mut conn, &project.id, &human, "Attended");
        let session = start_session(&mut conn, &unattended.id, "acceptEdits", &human).unwrap();
        start_session(&mut conn, &attended.id, "acceptEdits", &human).unwrap();
        conn.execute(
            "UPDATE sessions SET mode = 'unattended' WHERE id = ?1",
            [&session.id],
        )
        .unwrap();

        let band = autopilot_band(&conn, &project.id, NOW).unwrap();
        assert_eq!(band.running.len(), 1);
        assert_eq!(band.running[0].story.story_id, unattended.id);
        assert_eq!(band.running[0].session_id, session.id);
    });
}

#[test]
fn a_forming_batch_names_its_stories_and_when_it_closes() {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "First");
    let b = new_story(&mut conn, &project.id, &human, "Second");
    in_review(&conn, &a);
    in_review(&conn, &b);
    let (batch_id, _) =
        join_batch(&mut conn, &project.id, None, &[a.id.clone(), b.id.clone()]).unwrap();
    conn.execute(
        "UPDATE batches SET opened_at = '2026-11-28T09:55:00.000+00:00' WHERE id = ?1",
        [&batch_id],
    )
    .unwrap();

    let forming = autopilot_band(&conn, &project.id, NOW)
        .unwrap()
        .forming
        .expect("a forming Batch");
    assert_eq!(forming.batch_id, batch_id);
    assert_eq!(forming.closes_at, "2026-11-28T10:05:00+00:00");
    assert_eq!(forming.size, 4);
    let ids: Vec<_> = forming.stories.iter().map(|s| s.story_id.clone()).collect();
    assert_eq!(ids, [a.id, b.id]);
}

#[test]
fn a_batch_at_the_gate_carries_its_landing_and_its_expected_time() {
    let (mut conn, human, project) = seeded_project();
    let a = new_story(&mut conn, &project.id, &human, "First");
    in_review(&conn, &a);
    let (batch_id, _) =
        join_batch(&mut conn, &project.id, None, std::slice::from_ref(&a.id)).unwrap();
    conn.execute(
        "UPDATE batches SET state = 'landing', closed_at = '2026-11-28T09:50:00.000+00:00', gate_reruns = 1 WHERE id = ?1",
        [&batch_id],
    )
    .unwrap();

    let band = autopilot_band(&conn, &project.id, NOW).unwrap();
    assert!(band.forming.is_none());
    let gate = band.gate.expect("a Batch at the gate");
    assert_eq!(gate.batch_id, batch_id);
    assert_eq!(gate.state, "landing");
    assert_eq!(gate.started_at, "2026-11-28T09:50:00.000+00:00");
    assert_eq!(gate.expected_minutes, GATE_EXPECTED_MINUTES);
    assert_eq!(gate.gate_reruns, 1);
    assert_eq!(gate.stories.len(), 1);
}

#[test]
fn a_story_a_red_batch_sent_back_is_returned_with_its_corrections() {
    with_scratch_worktree_root(|_| {
        let (mut conn, human, project, _repo) = seeded_git_project();
        let returned = running_story(&mut conn, &project.id, &human, "Sent back");
        let taken = running_story(&mut conn, &project.id, &human, "Picked up again");
        let escalated = running_story(&mut conn, &project.id, &human, "Third time");
        append_correction(
            &conn,
            AUTOPILOT_ACTOR_ID,
            &returned.id,
            None,
            "gate: e2e failed",
        )
        .unwrap();
        append_correction(
            &conn,
            AUTOPILOT_ACTOR_ID,
            &taken.id,
            None,
            "gate: lint failed",
        )
        .unwrap();
        for _ in 0..3 {
            append_correction(&conn, AUTOPILOT_ACTOR_ID, &escalated.id, None, "gate: red").unwrap();
        }
        start_session(&mut conn, &taken.id, "acceptEdits", &human).unwrap();

        let band = autopilot_band(&conn, &project.id, NOW).unwrap();
        assert_eq!(band.returned.len(), 1);
        let story = &band.returned[0];
        assert_eq!(story.story.story_id, returned.id);
        assert_eq!((story.corrections, story.of), (1, 3));
        assert_eq!(story.reason.as_deref(), Some("gate: e2e failed"));
    });
}

#[test]
fn a_pause_and_the_batches_landed_today_show() {
    let (mut conn, human, project) = seeded_project();
    pause_project(&mut conn, &human, &project.id).unwrap();
    let a = new_story(&mut conn, &project.id, &human, "Today");
    in_review(&conn, &a);
    let (today, _) = join_batch(&mut conn, &project.id, None, std::slice::from_ref(&a.id)).unwrap();
    conn.execute(
        "UPDATE batches SET state = 'landed', closed_at = '2026-11-28T08:00:00.000+00:00' WHERE id = ?1",
        [&today],
    )
    .unwrap();
    let b = new_story(&mut conn, &project.id, &human, "Yesterday");
    in_review(&conn, &b);
    let (yesterday, _) =
        join_batch(&mut conn, &project.id, None, std::slice::from_ref(&b.id)).unwrap();
    conn.execute(
        "UPDATE batches SET state = 'landed', closed_at = '2026-11-27T23:00:00.000+00:00' WHERE id = ?1",
        [&yesterday],
    )
    .unwrap();

    let band = autopilot_band(&conn, &project.id, NOW).unwrap();
    assert!(band.paused);
    assert_eq!(
        (band.landed_today.stories, band.landed_today.batches),
        (1, 1)
    );
}
