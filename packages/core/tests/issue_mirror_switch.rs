//! The Issue mirror's switch (issue #2118): off, a project writes and polls nothing; on again, it
//! resumes where it stopped. Only the developer sets it.

mod common;

use std::time::Duration;

use common::seeded_project;
use flywheel_core::domain::epic::{self, EpicState};
use flywheel_core::domain::issue_mirror::{
    read_settings, run_mirror, set_settings, MirrorPacing, MirrorSettings,
};
use flywheel_core::domain::milestone::create_milestone;
use flywheel_core::domain::proposal::proposals_for_triage;
use flywheel_core::domain::session::agent_actor_id;
use flywheel_core::issue_forge::fake::FakeIssueForge;

fn fast() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::from_millis(1),
        max_writes: 100,
        poll_gap: Duration::ZERO,
    }
}

fn on() -> MirrorSettings {
    MirrorSettings {
        enabled: true,
        repo: Some("acme/app".into()),
        ..Default::default()
    }
}

#[test]
fn turning_the_mirror_off_stops_its_writes_and_its_poll_and_on_again_resumes() {
    let (mut conn, actor, project) = seeded_project();
    set_settings(&mut conn, &actor, &project.id, &on()).unwrap();
    let m = create_milestone(&mut conn, &project.id, &actor, "M", None).unwrap();
    let e = epic::create_epic(&mut conn, &actor, &m.id, "Mirror it").unwrap();
    epic::set_epic_state(&mut conn, &actor, &e.id, EpicState::Ready).unwrap();
    let forge = FakeIssueForge::new(100);

    set_settings(
        &mut conn,
        &actor,
        &project.id,
        &MirrorSettings {
            enabled: false,
            ..on()
        },
    )
    .unwrap();
    forge.opened_by("someone", "From outside", "text");
    run_mirror(&conn, &forge, fast());
    assert!(forge.log().is_empty(), "off writes nothing");
    assert!(forge.polls.borrow().is_empty(), "off polls nothing");
    assert!(proposals_for_triage(&conn, &project.id).unwrap().is_empty());
    assert!(!read_settings(&conn, &project.id).unwrap().enabled);
    assert_eq!(
        read_settings(&conn, &project.id).unwrap().repo.as_deref(),
        Some("acme/app"),
        "off keeps the repository"
    );

    set_settings(&mut conn, &actor, &project.id, &on()).unwrap();
    run_mirror(&conn, &forge, fast());
    assert!(!forge.log().is_empty(), "on again writes what was owed");
    assert!(!forge.polls.borrow().is_empty(), "on again polls");
    assert_eq!(proposals_for_triage(&conn, &project.id).unwrap().len(), 1);
}

#[test]
fn only_the_developer_sets_the_mirror() {
    let (mut conn, _, project) = seeded_project();
    let agent = agent_actor_id(&conn).unwrap();
    assert!(set_settings(&mut conn, &agent, &project.id, &on()).is_err());
    assert!(!read_settings(&conn, &project.id).unwrap().enabled);
}
