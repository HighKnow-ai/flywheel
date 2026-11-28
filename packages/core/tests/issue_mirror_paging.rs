//! The Issue mirror reads past one page of changed issues (issue #2118): a read that stopped short
//! continues from the newest issue it saw, and keeps no ETag until it has caught up.

mod common;

use std::time::Duration;

use common::seeded_project;
use flywheel_core::domain::issue_mirror::{run_mirror, set_settings, MirrorPacing, MirrorSettings};
use flywheel_core::domain::proposal::proposals_for_triage;
use flywheel_core::issue_forge::fake::FakeIssueForge;

fn fast() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::from_millis(1),
        max_writes: 100,
        poll_gap: Duration::ZERO,
    }
}

#[test]
fn more_than_one_read_of_issues_changed_are_all_taken_in_and_a_quiet_forge_then_costs_nothing() {
    let (mut conn, actor, project) = seeded_project();
    let settings = MirrorSettings {
        enabled: true,
        repo: Some("acme/app".into()),
        ..Default::default()
    };
    set_settings(&mut conn, &actor, &project.id, &settings).unwrap();
    let forge = FakeIssueForge::new(100);
    *forge.page_cap.borrow_mut() = 100;
    for n in 0..250 {
        forge.opened_by("someone", &format!("Issue {n}"), "text");
    }
    let triaged =
        |conn: &rusqlite::Connection| proposals_for_triage(conn, &project.id).unwrap().len();

    run_mirror(&conn, &forge, fast());
    let first = triaged(&conn);
    assert!(
        (100..=101).contains(&first),
        "one read takes in one page: {first}"
    );
    run_mirror(&conn, &forge, fast());
    run_mirror(&conn, &forge, fast());
    assert_eq!(triaged(&conn), 250, "three reads take in all 250");

    run_mirror(&conn, &forge, fast());
    run_mirror(&conn, &forge, fast());
    assert!(
        forge.polls.borrow().last().unwrap().1,
        "once caught up, a quiet forge answers 304"
    );
    assert_eq!(triaged(&conn), 250);
}
