//! A Story's blockers and not-before date (issue #2115): Launch refuses a Start while one holds, in
//! both modes, naming it; a Resume is never refused; `start_blocker` is the one read of it; only the
//! Developer writes them.

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::domain::authority::{grant_epic, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::epic::{set_epic_state, EpicState};
use flywheel_core::domain::issue_mirror::{run_mirror, set_settings, MirrorPacing, MirrorSettings};
use flywheel_core::domain::session::{close_session, SessionStatus};
use flywheel_core::domain::story::{set_story_state, Story, StoryState};
use flywheel_core::domain::story_blockers::{
    add_blocker, blockers, remove_blocker, set_not_before, start_blocker, Blocker,
};
use flywheel_core::issue_forge::fake::FakeIssueForge;
use flywheel_core::launch::{launch, Intent, LaunchPort, Launched, Mode, Refused};
use rusqlite::Connection;

#[derive(Default)]
struct RecordingPort {
    sent: usize,
}

impl LaunchPort for RecordingPort {
    fn find_claude(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn resolve_env(
        &mut self,
        _conn: &Connection,
        _project_id: &str,
    ) -> anyhow::Result<HashMap<String, String>> {
        Ok(HashMap::new())
    }

    fn merge_shim(
        &mut self,
        _env: &mut HashMap<String, String>,
        _run_id: &str,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    fn send(&mut self, _repo_path: &str, _request: &serde_json::Value) -> Result<(), String> {
        self.sent += 1;
        Ok(())
    }
}

const START: Intent<'static> = Intent::Start { instruction: "" };
const FUTURE: &str = "2099-01-01T00:00:00Z";

fn ready_story(conn: &mut Connection, actor: &str, project_id: &str, title: &str) -> Story {
    let story = new_story(conn, project_id, actor, title);
    set_story_state(conn, actor, &story.id, StoryState::Ready).unwrap();
    story
}

fn refused_start(conn: &mut Connection, story: &Story, mode: Mode) -> String {
    let Refused(reason) = launch(conn, &mut RecordingPort::default(), &story.id, START, mode)
        .expect_err("a blocked Start is refused");
    reason
}

fn started(conn: &mut Connection, story: &Story, mode: Mode) {
    launch(conn, &mut RecordingPort::default(), &story.id, START, mode)
        .expect("a Start with nothing holding goes out");
}

fn mirror_pacing() -> MirrorPacing {
    MirrorPacing {
        min_gap: Duration::from_millis(1),
        max_writes: 100,
        poll_gap: Duration::ZERO,
    }
}

#[test]
fn an_unmerged_story_blocks_a_start_until_it_merges() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let first = new_story(&mut conn, &project.id, &actor, "First");
        let second = ready_story(&mut conn, &actor, &project.id, "Second");
        add_blocker(
            &mut conn,
            &actor,
            &second.id,
            &Blocker::Story(first.id.clone()),
        )
        .unwrap();

        let reason = refused_start(&mut conn, &second, Mode::Attended);
        assert!(
            reason.starts_with("Start is blocked: waits on Story "),
            "{reason}"
        );
        assert!(reason.contains(&first.key), "{reason}");
        assert_eq!(
            start_blocker(&conn, &second.id).as_deref(),
            reason.strip_prefix("Start is blocked: ")
        );

        conn.execute(
            "UPDATE stories SET state = 'merged' WHERE id = ?1",
            [&first.id],
        )
        .unwrap();
        assert_eq!(start_blocker(&conn, &second.id), None);
        started(&mut conn, &second, Mode::Attended);
    });
}

#[test]
fn an_open_epic_blocks_a_start_until_it_is_done() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let other = new_story(&mut conn, &project.id, &actor, "Other epic");
        let story = ready_story(&mut conn, &actor, &project.id, "Waits");
        add_blocker(
            &mut conn,
            &actor,
            &story.id,
            &Blocker::Epic(other.epic_id.clone()),
        )
        .unwrap();

        let reason = refused_start(&mut conn, &story, Mode::Attended);
        assert!(reason.contains("waits on Epic "), "{reason}");

        conn.execute(
            "UPDATE epics SET state = 'done' WHERE id = ?1",
            [&other.epic_id],
        )
        .unwrap();
        started(&mut conn, &story, Mode::Attended);
    });
}

#[test]
fn an_open_mirrored_issue_blocks_a_start_until_the_mirror_reads_it_closed() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let settings = MirrorSettings {
            enabled: true,
            repo: Some("acme/app".into()),
            ..Default::default()
        };
        set_settings(&mut conn, &actor, &project.id, &settings).unwrap();
        let story = ready_story(&mut conn, &actor, &project.id, "Waits");
        set_epic_state(&mut conn, &actor, &story.epic_id, EpicState::Ready).unwrap();
        let forge = FakeIssueForge::new(100);
        let number = forge.opened_by("someone", "The release", "ships it");
        add_blocker(&mut conn, &actor, &story.id, &Blocker::Issue(number)).unwrap();

        let unread = refused_start(&mut conn, &story, Mode::Attended);
        assert!(unread.contains(&format!("issue #{number}")), "{unread}");

        run_mirror(&conn, &forge, mirror_pacing());
        let open = refused_start(&mut conn, &story, Mode::Attended);
        assert!(
            open.contains(&format!("issue #{number}: it is open")),
            "{open}"
        );

        forge.edited_on_forge(number, |i| i.closed = true);
        run_mirror(&conn, &forge, mirror_pacing());
        started(&mut conn, &story, Mode::Attended);
    });
}

#[test]
fn a_future_not_before_date_blocks_a_start_until_cleared() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = ready_story(&mut conn, &actor, &project.id, "Later");
        set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();

        let reason = refused_start(&mut conn, &story, Mode::Attended);
        assert_eq!(
            reason,
            "Start is blocked: not before 2099-01-01T00:00:00+00:00"
        );

        set_not_before(&mut conn, &actor, &story.id, Some("2000-01-01T00:00:00Z")).unwrap();
        assert_eq!(
            start_blocker(&conn, &story.id),
            None,
            "a date that has passed holds nothing"
        );
        set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();
        set_not_before(&mut conn, &actor, &story.id, None).unwrap();
        started(&mut conn, &story, Mode::Attended);
    });
}

#[test]
fn an_unattended_start_is_refused_by_a_blocker_too() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = ready_story(&mut conn, &actor, &project.id, "Granted");
        grant_epic(&mut conn, &actor, &story.epic_id).unwrap();
        set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();

        let reason = refused_start(&mut conn, &story, Mode::Unattended);
        assert!(reason.contains("not before 2099"), "{reason}");

        set_not_before(&mut conn, &actor, &story.id, None).unwrap();
        started(&mut conn, &story, Mode::Unattended);
    });
}

#[test]
fn a_blocker_added_later_does_not_refuse_a_resume() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = ready_story(&mut conn, &actor, &project.id, "Running");
        let blocker = new_story(&mut conn, &project.id, &actor, "Blocker");
        let mut port = RecordingPort::default();
        let Launched(first) =
            launch(&mut conn, &mut port, &story.id, START, Mode::Attended).unwrap();
        close_session(
            &mut conn,
            &first.run_id,
            SessionStatus::Failed,
            None,
            None,
            None,
        )
        .unwrap();
        add_blocker(&mut conn, &actor, &story.id, &Blocker::Story(blocker.id)).unwrap();
        set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();

        launch(
            &mut conn,
            &mut port,
            &story.id,
            Intent::Resume { note: "" },
            Mode::Attended,
        )
        .expect("work already started finishes");
    });
}

#[test]
fn start_blocker_names_the_first_holding_reason_and_none_when_nothing_holds() {
    let (mut conn, actor, project, _repo) = seeded_git_project();
    let one = new_story(&mut conn, &project.id, &actor, "One");
    let two = new_story(&mut conn, &project.id, &actor, "Two");
    let story = new_story(&mut conn, &project.id, &actor, "Waits");
    assert_eq!(start_blocker(&conn, &story.id), None);

    set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();
    add_blocker(
        &mut conn,
        &actor,
        &story.id,
        &Blocker::Story(two.id.clone()),
    )
    .unwrap();
    add_blocker(
        &mut conn,
        &actor,
        &story.id,
        &Blocker::Story(one.id.clone()),
    )
    .unwrap();
    add_blocker(
        &mut conn,
        &actor,
        &story.id,
        &Blocker::Story(one.id.clone()),
    )
    .unwrap();
    assert_eq!(
        blockers(&conn, &story.id).unwrap().len(),
        2,
        "a blocker is held once"
    );
    assert!(start_blocker(&conn, &story.id).unwrap().contains(&two.key));

    conn.execute(
        "UPDATE stories SET state = 'merged' WHERE id = ?1",
        [&two.id],
    )
    .unwrap();
    assert!(start_blocker(&conn, &story.id).unwrap().contains(&one.key));
    remove_blocker(
        &mut conn,
        &actor,
        &story.id,
        &Blocker::Story(one.id.clone()),
    )
    .unwrap();
    assert!(start_blocker(&conn, &story.id)
        .unwrap()
        .starts_with("not before"));
    set_not_before(&mut conn, &actor, &story.id, None).unwrap();
    assert_eq!(start_blocker(&conn, &story.id), None);
}

#[test]
fn the_acts_are_the_developers_and_are_recorded_as_the_actor() {
    let (mut conn, actor, project, _repo) = seeded_git_project();
    let blocker = new_story(&mut conn, &project.id, &actor, "Blocker");
    let story = new_story(&mut conn, &project.id, &actor, "Waits");
    let target = Blocker::Story(blocker.id.clone());

    let refused = add_blocker(&mut conn, AUTOPILOT_ACTOR_ID, &story.id, &target)
        .expect_err("Autopilot never edits blockers");
    assert!(
        format!("{refused:#}").contains("authority refused"),
        "{refused:#}"
    );
    assert!(set_not_before(&mut conn, AUTOPILOT_ACTOR_ID, &story.id, Some(FUTURE)).is_err());
    assert!(blockers(&conn, &story.id).unwrap().is_empty());

    add_blocker(&mut conn, &actor, &story.id, &target).unwrap();
    set_not_before(&mut conn, &actor, &story.id, Some(FUTURE)).unwrap();
    remove_blocker(&mut conn, &actor, &story.id, &target).unwrap();
    let rows: Vec<(String, String)> = {
        let mut stmt = conn
        .prepare("SELECT event_type, actor_id FROM events WHERE event_type LIKE 'story.blocker%' OR event_type = 'story.not_before_set' ORDER BY sequence")
        .unwrap();
        let found = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        found
    };
    assert_eq!(
        rows,
        [
            ("story.blocker_added".to_string(), actor.clone()),
            ("story.not_before_set".to_string(), actor.clone()),
            ("story.blocker_removed".to_string(), actor),
        ]
    );
    assert!(add_blocker(
        &mut conn,
        &story.id.clone(),
        &story.id,
        &Blocker::Story(story.id.clone())
    )
    .is_err());
}

#[test]
fn an_issue_blocker_is_refused_while_the_mirror_is_off() {
    let (mut conn, actor, project, _repo) = seeded_git_project();
    let story = new_story(&mut conn, &project.id, &actor, "Waits");

    let refused = add_blocker(&mut conn, &actor, &story.id, &Blocker::Issue(7))
        .expect_err("the mirror is off");

    assert!(
        format!("{refused:#}").contains("Issue mirror is off"),
        "{refused:#}"
    );
    assert!(blockers(&conn, &story.id).unwrap().is_empty());
}
