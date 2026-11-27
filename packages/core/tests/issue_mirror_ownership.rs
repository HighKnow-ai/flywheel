//! Field ownership in the Issue mirror (issue #2118): a GitHub edit to a field the board owns is put
//! back, explained in one comment, and filed in Triage; the fields GitHub owns are left alone.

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
    epic_id: String,
    story_id: String,
}

/// A mirrored project with one Ready Epic (issue 100) holding one Ready Story (issue 101).
fn fixture() -> Fixture {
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
    story::set_story_state(&mut conn, &actor, &s.id, StoryState::Ready).unwrap();
    Fixture {
        conn,
        actor,
        project_id: project.id,
        epic_id: e.id,
        story_id: s.id,
    }
}

fn mirrored() -> (Fixture, FakeIssueForge) {
    let f = fixture();
    let forge = FakeIssueForge::new(100);
    run_mirror(&f.conn, &forge, fast());
    assert_eq!(forge.issues.borrow().len(), 2);
    (f, forge)
}

fn writes_after(forge: &FakeIssueForge, before: usize) -> Vec<Write> {
    forge.log().split_off(before)
}

#[test]
fn a_create_made_but_never_stored_is_found_again_and_not_made_twice() {
    let f = fixture();
    let forge = FakeIssueForge::new(100);
    *forge.lose_next_create_reply.borrow_mut() = true;

    run_mirror(&f.conn, &forge, fast());
    assert_eq!(
        forge.issues.borrow().len(),
        1,
        "the forge made the Epic's issue"
    );
    run_mirror(&f.conn, &forge, fast());
    run_mirror(&f.conn, &forge, fast());

    let creates = forge
        .log()
        .into_iter()
        .filter(|w| matches!(w, Write::Create { .. }))
        .count();
    assert_eq!(
        creates,
        2,
        "the Epic once, its Story once: {:#?}",
        forge.log()
    );
    let numbers: Vec<i64> = f
        .conn
        .prepare("SELECT issue_number FROM epics UNION ALL SELECT issue_number FROM stories")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(numbers, vec![100, 101]);
}

#[test]
fn a_retitle_on_github_is_put_back_explained_and_filed_in_triage() {
    let (f, forge) = mirrored();
    forge.edited_on_forge(100, |i| i.title = "Something else".into());
    let before = forge.log().len();

    run_mirror(&f.conn, &forge, fast());

    assert_eq!(forge.issue(100).unwrap().title, "Mirror it");
    let log = writes_after(&forge, before);
    assert!(
        matches!(&log[..], [Write::Comment { number: 100, body }, Write::Edit { number: 100, title, .. }]
            if body.contains("title") && title == "Mirror it"),
        "{log:#?}"
    );
    let triage = proposals_for_triage(&f.conn, &f.project_id).unwrap();
    assert_eq!(triage.len(), 1);
    let p = &triage[0].proposal;
    assert_eq!((p.verb.as_str(), p.target_type.as_str()), ("amend", "epic"));
    assert_eq!(p.target_id.as_deref(), Some(f.epic_id.as_str()));
    assert_eq!(p.payload["text"], "Something else");

    run_mirror(&f.conn, &forge, fast());
    let announced = writes_after(&forge, before + 2);
    assert!(
        matches!(&announced[..], [Write::Comment { number: 100, body }] if body.contains("Proposal")),
        "the Proposal waiting on the Epic is announced once: {announced:#?}"
    );
    let settled = forge.log().len();
    run_mirror(&f.conn, &forge, fast());
    run_mirror(&f.conn, &forge, fast());
    assert_eq!(
        forge.log().len(),
        settled,
        "the put-back is not edited again"
    );
    assert_eq!(
        proposals_for_triage(&f.conn, &f.project_id).unwrap().len(),
        1
    );
    assert!(
        forge.polls.borrow().last().unwrap().1,
        "a quiet forge answers 304"
    );
}

#[test]
fn accepting_the_proposal_moves_the_board_and_the_issue_follows() {
    let (mut f, forge) = mirrored();
    forge.edited_on_forge(100, |i| i.title = "Better name".into());
    run_mirror(&f.conn, &forge, fast());
    let id = proposals_for_triage(&f.conn, &f.project_id).unwrap()[0]
        .proposal
        .id
        .clone();

    accept_proposal(&mut f.conn, &f.actor, &id).unwrap();
    run_mirror(&f.conn, &forge, fast());

    assert_eq!(forge.issue(100).unwrap().title, "Better name");
}

#[test]
fn a_close_on_github_is_reopened_and_filed_as_a_drop() {
    let (f, forge) = mirrored();
    forge.edited_on_forge(101, |i| i.closed = true);
    let before = forge.log().len();

    run_mirror(&f.conn, &forge, fast());

    assert!(!forge.issue(101).unwrap().closed);
    let log = writes_after(&forge, before);
    assert!(
        matches!(
            &log[..],
            [
                Write::Comment { number: 101, .. },
                Write::Reopen { number: 101 }
            ]
        ),
        "{log:#?}"
    );
    let triage = proposals_for_triage(&f.conn, &f.project_id).unwrap();
    let p = &triage[0].proposal;
    assert_eq!(
        (p.verb.as_str(), p.target_type.as_str()),
        ("retire", "story")
    );
    assert_eq!(p.target_id.as_deref(), Some(f.story_id.as_str()));
}

#[test]
fn an_edited_text_and_a_changed_state_label_are_put_back_in_one_edit() {
    let (f, forge) = mirrored();
    forge.edited_on_forge(101, |i| {
        i.body = format!("Rewritten\n\n{}", i.body.rsplit("\n\n").next().unwrap());
        i.labels = vec!["flywheel:merged".into()];
    });
    let held = forge.issue(101).unwrap();
    assert_eq!(held.labels, ["flywheel:merged"]);
    let before = forge.log().len();

    run_mirror(&f.conn, &forge, fast());

    let log = writes_after(&forge, before);
    assert!(
        matches!(&log[..], [Write::Comment { .. }, Write::Edit { number: 101, add, remove, body, .. }]
            if add == "flywheel:ready" && remove == "flywheel:merged" && body.contains("Board key")),
        "{log:#?}"
    );
    assert_eq!(forge.issue(101).unwrap().labels, ["flywheel:ready"]);
    let verbs: Vec<(String, String)> = proposals_for_triage(&f.conn, &f.project_id)
        .unwrap()
        .into_iter()
        .map(|t| (t.proposal.verb, t.proposal.payload["field"].to_string()))
        .collect();
    assert_eq!(verbs.len(), 2, "{verbs:?}");
}

#[test]
fn what_github_owns_is_never_touched() {
    let (f, forge) = mirrored();
    forge.edited_on_forge(100, |i| i.labels.push("bug".into()));
    let before = forge.log().len();

    run_mirror(&f.conn, &forge, fast());

    assert!(writes_after(&forge, before).is_empty());
    assert!(proposals_for_triage(&f.conn, &f.project_id)
        .unwrap()
        .is_empty());
    assert_eq!(forge.issue(100).unwrap().labels, ["flywheel:ready", "bug"]);
}

#[test]
fn a_put_back_that_fails_is_tried_again_without_a_second_proposal() {
    let (f, forge) = mirrored();
    forge.edited_on_forge(100, |i| i.title = "Nope".into());
    *forge.fail_next.borrow_mut() = 1;

    run_mirror(&f.conn, &forge, fast());
    assert_eq!(forge.issue(100).unwrap().title, "Nope");
    run_mirror(&f.conn, &forge, fast());

    assert_eq!(forge.issue(100).unwrap().title, "Mirror it");
    assert_eq!(
        proposals_for_triage(&f.conn, &f.project_id).unwrap().len(),
        1
    );
}
