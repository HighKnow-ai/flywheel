//! The Issue mirror's comments (issue #2118): a mirrored record that starts waiting on the developer
//! gets one comment on its issue, and a comment never acts and never reaches a Context packet.

mod common;

use std::time::Duration;

use flywheel_core::context_packet::build_context_packet;
use flywheel_core::domain::epic::{self, EpicState};
use flywheel_core::domain::issue_mirror::{run_mirror, set_settings, MirrorPacing, MirrorSettings};
use flywheel_core::domain::issue_mirror_refs::{issue_awaited, write_issue_refs};
use flywheel_core::domain::milestone::create_milestone;
use flywheel_core::domain::readiness::{readiness, Readiness, ReadinessInput};
use flywheel_core::domain::story::{self, StoryState};
use flywheel_core::ids::new_id;
use flywheel_core::issue_forge::fake::{FakeIssueForge, Write};
use rusqlite::{params, Connection};

fn fast() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::ZERO,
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
    forge: FakeIssueForge,
    _repo: tempfile::TempDir,
}

/// A mirrored project (login `dev-1`) with a Ready Epic (issue 100) and a Ready Story (issue 101),
/// both made on the forge.
fn fixture(login: Option<&str>) -> Fixture {
    let (mut conn, actor, project, repo) = common::seeded_git_project();
    set_settings(
        &mut conn,
        &actor,
        &project.id,
        &MirrorSettings {
            enabled: true,
            repo: Some("acme/app".into()),
            forge_login: login.map(str::to_string),
            ..Default::default()
        },
    )
    .unwrap();
    let m = create_milestone(&mut conn, &project.id, &actor, "M", None).unwrap();
    let e = epic::create_epic(&mut conn, &actor, &m.id, "Mirror it").unwrap();
    epic::set_epic_state(&mut conn, &actor, &e.id, EpicState::Ready).unwrap();
    let s = story::create_story(&mut conn, &actor, &e.id, "First").unwrap();
    story::set_story_state(&mut conn, &actor, &s.id, StoryState::Ready).unwrap();
    let forge = FakeIssueForge::new(100);
    run_mirror(&conn, &forge, fast());
    Fixture {
        conn,
        actor,
        project_id: project.id,
        epic_id: e.id,
        story_id: s.id,
        forge,
        _repo: repo,
    }
}

impl Fixture {
    fn set_state(&self, state: &str) {
        self.conn
            .execute(
                "UPDATE stories SET state = ?1 WHERE id = ?2",
                params![state, self.story_id],
            )
            .unwrap();
    }

    fn session(&self, ended_at: Option<&str>, reason: Option<&str>) {
        let status = if ended_at.is_some() {
            "interrupted"
        } else {
            "running"
        };
        self.conn
            .execute(
                "INSERT INTO sessions (id, kind, story_id, project_id, actor_id, status, permission_mode, log_path, \
                 started_at, ended_at, ending_reason) VALUES (?1, 'story', ?2, ?3, ?4, ?5, 'acceptEdits', '/log', '2026-10-01T00:00:00Z', ?6, ?7)",
                params![new_id(), self.story_id, self.project_id, self.actor, status, ended_at, reason],
            )
            .unwrap();
    }

    fn proposal(&self, session_id: &str) {
        self.conn
            .execute(
                "INSERT INTO proposals (id, project_id, session_id, epic_id, verb, target_type, payload, state, created_by, created_at) \
                 VALUES (?1, ?2, ?3, ?4, 'create', 'story', '{}', 'pending', ?5, '2026-10-02T00:00:00Z')",
                params![new_id(), self.project_id, session_id, self.epic_id, self.actor],
            )
            .unwrap();
    }

    fn comments(&self) -> Vec<(u64, String)> {
        self.forge
            .log()
            .into_iter()
            .filter_map(|w| match w {
                Write::Comment { number, body } => Some((number, body)),
                _ => None,
            })
            .collect()
    }

    fn tick(&self) {
        run_mirror(&self.conn, &self.forge, fast());
    }
}

#[test]
fn a_story_in_review_gets_one_comment_that_mentions_the_developer() {
    let f = fixture(Some("dev-1"));
    assert!(f.comments().is_empty());

    f.set_state("in_review");
    f.tick();
    f.tick();

    let comments = f.comments();
    assert_eq!(comments.len(), 1, "{comments:#?}");
    let (number, body) = &comments[0];
    assert_eq!(*number, 101);
    assert!(body.starts_with("@dev-1 "), "{body}");
    assert!(
        body.contains("In review") && body.contains("Needs you"),
        "{body}"
    );
    assert!(!body.contains("http"), "{body}");
}

#[test]
fn a_wait_that_ends_and_begins_again_comments_again() {
    let f = fixture(Some("dev-1"));
    f.set_state("in_review");
    f.tick();
    f.set_state("running");
    f.tick();
    f.set_state("in_review");
    f.tick();
    assert_eq!(f.comments().len(), 2);
}

#[test]
fn no_login_means_no_mention() {
    let f = fixture(None);
    f.set_state("in_review");
    f.tick();
    let comments = f.comments();
    assert_eq!(comments.len(), 1);
    assert!(!comments[0].1.contains('@'), "{}", comments[0].1);
}

#[test]
fn a_stopped_story_gets_one_comment() {
    let f = fixture(Some("dev-1"));
    f.set_state("running");
    f.session(Some("2026-10-01T02:00:00Z"), Some("crash"));
    f.tick();
    f.tick();
    let comments = f.comments();
    assert_eq!(comments.len(), 1, "{comments:#?}");
    assert_eq!(comments[0].0, 101);
    assert!(comments[0].1.contains("Stopped"), "{}", comments[0].1);
}

#[test]
fn a_stop_the_developer_made_gets_no_comment() {
    let f = fixture(Some("dev-1"));
    f.set_state("running");
    f.session(Some("2026-10-01T02:00:00Z"), Some("stopped_by_developer"));
    f.tick();
    assert!(f.comments().is_empty());
}

#[test]
fn proposals_awaiting_triage_on_an_epic_are_one_comment_per_batch() {
    let f = fixture(Some("dev-1"));
    f.set_state("running");
    let session = new_id();
    f.conn
        .execute(
            "INSERT INTO sessions (id, kind, story_id, project_id, actor_id, status, permission_mode, log_path, started_at) \
             VALUES (?1, 'story', ?2, ?3, ?4, 'running', 'acceptEdits', '/log', '2026-10-01T00:00:00Z')",
            params![session, f.story_id, f.project_id, f.actor],
        )
        .unwrap();
    for _ in 0..3 {
        f.proposal(&session);
    }
    f.tick();
    f.tick();

    let comments = f.comments();
    assert_eq!(comments.len(), 1, "{comments:#?}");
    assert_eq!(comments[0].0, 100);
    assert!(
        comments[0].1.contains("3 Proposals wait"),
        "{}",
        comments[0].1
    );
}

#[test]
fn a_comment_never_reaches_a_context_packet() {
    let f = fixture(Some("dev-1"));
    f.set_state("in_review");
    f.tick();
    let body = f.comments().remove(0).1;

    let packet = build_context_packet(&f.conn, &f.story_id, "").unwrap();
    assert!(!packet.contains(&body), "{packet}");
    assert!(!packet.contains("@dev-1"), "{packet}");
    assert!(!packet.contains("Needs you"), "{packet}");
}

#[test]
fn a_story_whose_issue_is_not_made_yet_is_refused_for_landing() {
    let f = fixture(Some("dev-1"));
    assert!(!issue_awaited(&f.conn, &f.story_id).unwrap());

    f.conn
        .execute(
            "UPDATE stories SET issue_number = NULL, state = 'in_review' WHERE id = ?1",
            params![f.story_id],
        )
        .unwrap();
    assert!(issue_awaited(&f.conn, &f.story_id).unwrap());
    let story = story::get_story(&f.conn, &f.story_id).unwrap().unwrap();
    assert_eq!(story.state, StoryState::InReview.as_str());
    let refused = readiness(
        ReadinessInput {
            story: &story,
            worktree: None,
            worktree_on_disk: false,
            repo: std::path::Path::new("/repo"),
            with_failing_checks: false,
            issue_awaited: true,
        },
        || unreachable!("the issue refuses before the review is read"),
    )
    .unwrap();
    match refused {
        Readiness::Refused(reason) => assert!(reason.contains("still in the outbox"), "{reason}"),
        Readiness::Ready(_) => panic!("a Story without its issue landed"),
    }
}

#[test]
fn the_commit_references_follow_the_mirror() {
    let f = fixture(None);
    let hooks = tempfile::tempdir().unwrap();
    let key: String = f
        .conn
        .query_row(
            "SELECT lower(key) FROM stories WHERE id = ?1",
            params![f.story_id],
            |r| r.get(0),
        )
        .unwrap();
    let file = hooks.path().join("issue-refs").join(&key);

    write_issue_refs(&f.conn, &f.project_id, hooks.path()).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "101");

    f.conn
        .execute("UPDATE projects SET mirror_enabled = 0", [])
        .unwrap();
    write_issue_refs(&f.conn, &f.project_id, hooks.path()).unwrap();
    assert!(!file.exists());
}
