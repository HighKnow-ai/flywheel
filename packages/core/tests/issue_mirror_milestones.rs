//! The Issue mirror copies Milestones, and puts back a milestone or a parent changed on GitHub
//! (issue #2118): the board owns both.

mod common;

use std::time::Duration;

use common::seeded_project;
use flywheel_core::domain::epic::{self, EpicState};
use flywheel_core::domain::issue_mirror::{run_mirror, set_settings, MirrorPacing, MirrorSettings};
use flywheel_core::domain::milestone::create_milestone;
use flywheel_core::domain::proposal::proposals_for_triage;
use flywheel_core::domain::story::{self, StoryState};
use flywheel_core::issue_forge::fake::{FakeIssueForge, Write};
use flywheel_core::issue_forge::Parent;
use rusqlite::Connection;

fn fast() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::from_millis(1),
        max_writes: 100,
        poll_gap: Duration::ZERO,
    }
}

/// A mirrored project: Milestone "Launch" holds a Ready Epic (issue 100) with a Ready Story (101).
fn mirrored() -> (Connection, String, FakeIssueForge) {
    let (mut conn, actor, project) = seeded_project();
    let settings = MirrorSettings {
        enabled: true,
        repo: Some("acme/app".into()),
        ..Default::default()
    };
    set_settings(&mut conn, &actor, &project.id, &settings).unwrap();
    let m = create_milestone(&mut conn, &project.id, &actor, "Launch", None).unwrap();
    let e = epic::create_epic(&mut conn, &actor, &m.id, "Mirror it").unwrap();
    epic::set_epic_state(&mut conn, &actor, &e.id, EpicState::Ready).unwrap();
    let s = story::create_story(&mut conn, &actor, &e.id, "First").unwrap();
    story::set_story_state(&mut conn, &actor, &s.id, StoryState::Ready).unwrap();
    let forge = FakeIssueForge::new(100);
    run_mirror(&conn, &forge, fast());
    (conn, project.id, forge)
}

#[test]
fn a_milestone_is_made_once_and_its_epic_and_story_are_put_in_it() {
    let (conn, _, forge) = mirrored();

    let log = forge.log();
    let made = log
        .iter()
        .filter(|w| matches!(w, Write::Milestone(t) if t == "Launch"))
        .count();
    assert_eq!(made, 1, "{log:#?}");
    for number in [100, 101] {
        assert_eq!(
            forge.issue(number).unwrap().milestone.as_deref(),
            Some("Launch")
        );
    }

    let settled = forge.log().len();
    run_mirror(&conn, &forge, fast());
    run_mirror(&conn, &forge, fast());
    assert_eq!(forge.log().len(), settled, "a quiet board writes nothing");
}

#[test]
fn a_milestone_changed_on_github_is_put_back_and_filed_in_triage() {
    let (conn, project_id, forge) = mirrored();
    forge.edited_on_forge(101, |i| i.milestone = Some("Elsewhere".into()));
    let before = forge.log().len();

    run_mirror(&conn, &forge, fast());

    assert_eq!(
        forge.issue(101).unwrap().milestone.as_deref(),
        Some("Launch")
    );
    let log = forge.log().split_off(before);
    assert!(
        log.iter().any(
            |w| matches!(w, Write::SetMilestone { number: 101, title: Some(t) } if t == "Launch")
        ),
        "{log:#?}"
    );
    let triage = proposals_for_triage(&conn, &project_id).unwrap();
    let filed: Vec<_> = triage
        .iter()
        .filter(|t| t.proposal.payload["field"] == "milestone")
        .collect();
    assert_eq!(filed.len(), 1);
    assert_eq!(filed[0].proposal.target_type.as_str(), "story");
    assert_eq!(filed[0].proposal.payload["text"], "Elsewhere");
}

#[test]
fn a_story_moved_to_another_parent_on_github_goes_back_under_its_epic() {
    let (conn, project_id, forge) = mirrored();
    let other = forge.opened_by("someone", "Another", "text");
    forge.edited_on_forge(101, |i| i.parent = Parent::Issue(other));
    let before = forge.log().len();

    run_mirror(&conn, &forge, fast());

    assert_eq!(forge.issue(101).unwrap().parent, Parent::Issue(100));
    assert!(forge.log().split_off(before).contains(&Write::SubIssue {
        parent: 100,
        child: 101
    }),);
    let triage = proposals_for_triage(&conn, &project_id).unwrap();
    assert!(triage
        .iter()
        .any(|t| t.proposal.payload["field"] == "parent"
            && t.proposal.payload["text"] == format!("#{other}")));
}

#[test]
fn an_epic_made_a_sub_issue_on_github_is_taken_out_again() {
    let (conn, _, forge) = mirrored();
    let other = forge.opened_by("someone", "Another", "text");
    forge.edited_on_forge(100, |i| i.parent = Parent::Issue(other));

    run_mirror(&conn, &forge, fast());

    assert_eq!(forge.issue(100).unwrap().parent, Parent::NoParent);
}

#[test]
fn a_forge_that_does_not_name_the_parent_is_not_read_as_having_none() {
    let (conn, _, forge) = mirrored();
    forge.edited_on_forge(101, |i| i.parent = Parent::Unknown);
    let before = forge.log().len();

    run_mirror(&conn, &forge, fast());

    assert_eq!(forge.log().len(), before);
}

#[test]
fn a_milestone_renamed_on_the_board_moves_its_issues_to_the_new_milestone() {
    let (conn, _, forge) = mirrored();
    conn.execute("UPDATE milestones SET title = 'Beta'", [])
        .unwrap();

    run_mirror(&conn, &forge, fast());

    for number in [100, 101] {
        assert_eq!(
            forge.issue(number).unwrap().milestone.as_deref(),
            Some("Beta")
        );
    }
    assert!(forge.log().contains(&Write::Milestone("Beta".into())));
}
