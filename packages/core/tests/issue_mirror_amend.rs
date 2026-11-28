//! A Proposal for a reopen made on GitHub, and an accepted Story Amend applied to the board and the
//! mirrored issue (issue #2118).

mod common;

use std::time::Duration;

use common::seeded_project;
use flywheel_core::domain::epic::{self, EpicState};
use flywheel_core::domain::issue_mirror::{run_mirror, set_settings, MirrorPacing, MirrorSettings};
use flywheel_core::domain::milestone::create_milestone;
use flywheel_core::domain::proposal::{accept_proposal, proposals_for_triage};
use flywheel_core::domain::story::{self, StoryState};
use flywheel_core::issue_forge::fake::{FakeIssueForge, Write};
use rusqlite::Connection;

fn fast() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::from_millis(1),
        max_writes: 100,
        poll_gap: Duration::ZERO,
    }
}

struct Fixture {
    conn: Connection,
    actor: String,
    project_id: String,
    story_id: String,
}

/// A mirrored project: a Ready Epic (issue 100) with a Ready Story (101) that has a description.
fn mirrored() -> (Fixture, FakeIssueForge) {
    let (mut conn, actor, project) = seeded_project();
    let settings = MirrorSettings {
        enabled: true,
        repo: Some("acme/app".into()),
        ..Default::default()
    };
    set_settings(&mut conn, &actor, &project.id, &settings).unwrap();
    let m = create_milestone(&mut conn, &project.id, &actor, "M", None).unwrap();
    let e = epic::create_epic(&mut conn, &actor, &m.id, "Mirror it").unwrap();
    epic::set_epic_state(&mut conn, &actor, &e.id, EpicState::Ready).unwrap();
    let s = story::create_story(&mut conn, &actor, &e.id, "First").unwrap();
    story::update_story(&mut conn, &actor, &s.id, "First", Some("The old text")).unwrap();
    story::set_story_state(&mut conn, &actor, &s.id, StoryState::Ready).unwrap();
    let forge = FakeIssueForge::new(100);
    run_mirror(&conn, &forge, fast());
    (
        Fixture {
            conn,
            actor,
            project_id: project.id,
            story_id: s.id,
        },
        forge,
    )
}

fn pending(f: &Fixture, field: &str) -> String {
    proposals_for_triage(&f.conn, &f.project_id)
        .unwrap()
        .into_iter()
        .find(|t| t.proposal.payload["field"] == field)
        .unwrap_or_else(|| panic!("no Proposal for {field}"))
        .proposal
        .id
}

#[test]
fn a_reopen_on_github_of_a_closed_record_is_closed_again_and_filed_in_triage() {
    let (mut f, forge) = mirrored();
    f.conn
        .execute(
            "UPDATE stories SET state = 'merged' WHERE id = ?1",
            [&f.story_id],
        )
        .unwrap();
    run_mirror(&f.conn, &forge, fast());
    assert!(forge.issue(101).unwrap().closed);
    forge.edited_on_forge(101, |i| i.closed = false);
    let before = forge.log().len();

    run_mirror(&f.conn, &forge, fast());

    assert!(forge.issue(101).unwrap().closed, "the board closed it");
    assert!(forge
        .log()
        .split_off(before)
        .iter()
        .any(|w| matches!(w, Write::Close { number: 101, .. })));
    let id = pending(&f, "reopened");
    let filed = proposals_for_triage(&f.conn, &f.project_id)
        .unwrap()
        .into_iter()
        .find(|t| t.proposal.id == id)
        .unwrap();
    assert_eq!(
        filed.proposal.payload["issue"], 101,
        "the Proposal names the issue it came from"
    );
    run_mirror(&f.conn, &forge, fast());
    assert_eq!(
        proposals_for_triage(&f.conn, &f.project_id)
            .unwrap()
            .iter()
            .filter(|t| t.proposal.payload["field"] == "reopened")
            .count(),
        1,
        "one Proposal, however often the poll sees it"
    );

    accept_proposal(&mut f.conn, &f.actor, &id).unwrap();
    run_mirror(&f.conn, &forge, fast());
    assert!(
        forge.issue(101).unwrap().closed,
        "accepting a reopen changes nothing on the board, so the issue stays closed"
    );
}

#[test]
fn an_accepted_story_retitle_changes_the_board_and_the_issue_follows() {
    let (mut f, forge) = mirrored();
    forge.edited_on_forge(101, |i| i.title = "Better".into());
    run_mirror(&f.conn, &forge, fast());
    assert_eq!(forge.issue(101).unwrap().title, "First");

    let id = pending(&f, "title");
    accept_proposal(&mut f.conn, &f.actor, &id).unwrap();
    run_mirror(&f.conn, &forge, fast());

    let board = story::get_story(&f.conn, &f.story_id).unwrap().unwrap();
    assert_eq!(board.title, "Better");
    assert_eq!(forge.issue(101).unwrap().title, "Better");
    let settled = forge.log().len();
    run_mirror(&f.conn, &forge, fast());
    assert_eq!(forge.log().len(), settled);
}

#[test]
fn an_accepted_story_text_edit_rewrites_the_description() {
    let (mut f, forge) = mirrored();
    forge.edited_on_forge(101, |i| {
        i.body = i.body.replace("The old text", "The new text")
    });
    run_mirror(&f.conn, &forge, fast());
    assert!(forge.issue(101).unwrap().body.contains("The old text"));

    let id = pending(&f, "body");
    accept_proposal(&mut f.conn, &f.actor, &id).unwrap();
    run_mirror(&f.conn, &forge, fast());

    let board = story::get_story(&f.conn, &f.story_id).unwrap().unwrap();
    assert_eq!(board.description.as_deref(), Some("The new text"));
    assert!(forge.issue(101).unwrap().body.contains("The new text"));
}
