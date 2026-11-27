//! A board write returns the notices it caused; the host emits them after the commit
//! (ADR draft 7). Every write converted so far is listed here.

mod common;

use flywheel_core::domain::task::{
    add_task, move_task, rename_task, set_task_note, set_task_state, TaskState,
};
use flywheel_core::notice::{Notice, Notices};

#[test]
fn every_board_write_returns_a_notice_for_what_it_changed() {
    let (mut conn, human, project) = common::seeded_project();
    let story = common::new_story(&mut conn, &project.id, &human, "S");
    let task = add_task(&mut conn, &human, &story.id, "One").unwrap();
    let expected = Notices::one(Notice::new(&project.id, "task", &task.id));

    assert_eq!(
        rename_task(&mut conn, &human, &task.id, "Two").unwrap(),
        expected
    );
    assert_eq!(
        set_task_note(&mut conn, &human, &task.id, "n").unwrap(),
        expected
    );
    assert_eq!(
        move_task(&mut conn, &human, &task.id, None).unwrap(),
        expected
    );
    assert_eq!(
        set_task_state(&mut conn, &human, &task.id, TaskState::Doing, None).unwrap(),
        expected
    );
}

#[test]
fn a_refused_write_returns_no_notice() {
    let (mut conn, human, project) = common::seeded_project();
    let story = common::new_story(&mut conn, &project.id, &human, "S");
    let task = add_task(&mut conn, &human, &story.id, "One").unwrap();
    assert!(rename_task(&mut conn, &human, &task.id, "  ").is_err());
}
