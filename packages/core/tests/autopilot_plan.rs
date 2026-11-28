//! The Autopilot plan (ADR 50) is pure: each rule is a table row over a snapshot value.

mod common;

use common::{new_story, seeded_project};
use flywheel_core::autopilot::rules::{
    plan, Action, FormingBatch, LandingKind, LimitStatus, LimitView, Limits, ProjectView, RiskLane,
    Snapshot, StoryView, PREPARE_ONLY_REASON,
};
use flywheel_core::autopilot::snapshot::load_snapshot;
use flywheel_core::domain::authority::grant_epic;
use flywheel_core::domain::story::{set_story_state, StoryState};
use flywheel_core::domain::story_blockers::{add_blocker, Blocker};
use jiff::Timestamp;

fn now() -> Timestamp {
    "2026-11-28T12:00:00Z".parse().unwrap()
}

fn story(id: &str) -> StoryView {
    StoryView {
        id: id.to_string(),
        state: StoryState::Ready,
        granted: true,
        prepare_only: false,
        blocked: None,
        lane: None,
        corrected: false,
        landable: false,
    }
}

fn project(id: &str, running: usize, stories: Vec<StoryView>) -> ProjectView {
    ProjectView {
        id: id.to_string(),
        running_unattended: running,
        paused: false,
        limits: Vec::new(),
        stories,
        landing: LandingKind::Batch,
        forming: None,
    }
}

fn limit(
    kind: &str,
    status: LimitStatus,
    utilization: Option<f64>,
    resets_at: Option<&str>,
) -> LimitView {
    LimitView {
        limit_type: kind.to_string(),
        status,
        utilization,
        resets_at: resets_at.map(|t| t.parse().unwrap()),
    }
}

fn snapshot(projects: Vec<ProjectView>) -> Snapshot {
    Snapshot {
        projects,
        last_served_project: None,
    }
}

fn started(actions: &[Action]) -> Vec<&str> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Start { story_id, .. } => Some(story_id.as_str()),
            _ => None,
        })
        .collect()
}

fn stories(prefix: &str, n: usize) -> Vec<StoryView> {
    (1..=n).map(|i| story(&format!("{prefix}{i}"))).collect()
}

#[test]
fn plan_starts_ready_stories_up_to_the_cap_in_epic_order() {
    let table = [
        (0, 6, vec!["a1", "a2", "a3", "a4"]),
        (3, 6, vec!["a1"]),
        (4, 6, vec![]),
        (6, 6, vec![]),
        (0, 2, vec!["a1", "a2"]),
    ];
    for (running, ready, expected) in table {
        let snap = snapshot(vec![project("A", running, stories("a", ready))]);
        let actions = plan(&snap, now(), &Limits::default());
        assert_eq!(
            started(&actions),
            expected,
            "{running} running, {ready} ready"
        );
    }
}

#[test]
fn plan_serves_projects_round_robin_from_the_one_after_the_last_served() {
    let projects = || {
        vec![
            project("A", 0, stories("a", 3)),
            project("B", 0, stories("b", 3)),
        ]
    };
    let mut snap = snapshot(projects());
    assert_eq!(
        started(&plan(&snap, now(), &Limits::default())),
        ["a1", "b1", "a2", "b2"]
    );

    snap.last_served_project = Some("A".to_string());
    assert_eq!(
        started(&plan(&snap, now(), &Limits::default())),
        ["b1", "a1", "b2", "a2"]
    );

    snap.last_served_project = Some("B".to_string());
    assert_eq!(
        started(&plan(&snap, now(), &Limits::default())),
        ["a1", "b1", "a2", "b2"]
    );
}

#[test]
fn plan_counts_the_running_sessions_of_every_project_against_one_cap() {
    let snap = snapshot(vec![
        project("A", 2, stories("a", 3)),
        project("B", 1, stories("b", 3)),
    ]);
    assert_eq!(started(&plan(&snap, now(), &Limits::default())), ["a1"]);
}

#[test]
fn plan_lets_a_warning_lower_the_cap_of_its_project_only() {
    let mut warned = project("A", 0, stories("a", 4));
    warned.limits = vec![limit(
        "five_hour",
        LimitStatus::Warning,
        Some(0.8),
        Some("2026-11-28T15:00:00Z"),
    )];
    let snap = snapshot(vec![warned, project("B", 0, stories("b", 1))]);
    let actions = plan(&snap, now(), &Limits::default());

    assert_eq!(started(&actions), ["a1", "b1", "a2"]);
    assert!(matches!(
        &actions[0],
        Action::BackOff { project_id, cap: 2, .. } if project_id == "A"
    ));
}

#[test]
fn plan_holds_new_starts_of_a_rejected_project_until_the_reset_time() {
    let rejected = |resets_at: Option<&str>| {
        let mut p = project("A", 0, stories("a", 2));
        p.limits = vec![limit(
            "five_hour",
            LimitStatus::Rejected,
            Some(1.0),
            resets_at,
        )];
        snapshot(vec![p])
    };

    let before = plan(
        &rejected(Some("2026-11-28T12:00:01Z")),
        now(),
        &Limits::default(),
    );
    assert!(started(&before).is_empty());
    let Action::BackOff { cap: 0, reason, .. } = &before[0] else {
        panic!("a hold is a back-off to 0: {before:?}");
    };
    assert!(reason.contains("2026-11-28T12:00:01"), "{reason}");

    let at_reset = plan(
        &rejected(Some("2026-11-28T12:00:00Z")),
        now(),
        &Limits::default(),
    );
    assert_eq!(started(&at_reset), ["a1", "a2"], "the reset time has come");
    assert!(!at_reset.iter().any(|a| matches!(a, Action::BackOff { .. })));

    let unknown = plan(&rejected(None), now(), &Limits::default());
    assert!(started(&unknown).is_empty(), "no reset time: held");
}

#[test]
fn plan_starts_nothing_past_seventy_percent_of_the_weekly_limit() {
    let table = [(0.50, 2), (0.70, 2), (0.71, 0), (0.95, 0)];
    for (utilization, expected) in table {
        let mut p = project("A", 0, stories("a", 2));
        p.limits = vec![limit(
            "seven_day",
            LimitStatus::Allowed,
            Some(utilization),
            Some("2026-11-30T00:00:00Z"),
        )];
        let actions = plan(&snapshot(vec![p]), now(), &Limits::default());
        assert_eq!(started(&actions).len(), expected, "{utilization}");
    }

    let mut other_limit = project("A", 0, stories("a", 2));
    other_limit.limits = vec![limit("five_hour", LimitStatus::Allowed, Some(0.95), None)];
    assert_eq!(
        started(&plan(
            &snapshot(vec![other_limit]),
            now(),
            &Limits::default()
        ))
        .len(),
        2,
        "only the weekly limit has the 70% rule"
    );
}

#[test]
fn plan_starts_no_story_of_an_epic_with_no_live_grant() {
    let mut ungranted = story("a1");
    ungranted.granted = false;
    let snap = snapshot(vec![project("A", 0, vec![ungranted, story("a2")])]);
    let actions = plan(&snap, now(), &Limits::default());
    assert_eq!(
        actions,
        [Action::Start {
            project_id: "A".into(),
            story_id: "a2".into()
        }]
    );
}

#[test]
fn plan_starts_only_ready_stories() {
    let mut running = story("a1");
    running.state = StoryState::Running;
    let snap = snapshot(vec![project("A", 0, vec![running])]);
    assert!(plan(&snap, now(), &Limits::default()).is_empty());
}

#[test]
fn plan_skips_a_story_with_an_open_blocker_and_says_why() {
    let mut blocked = story("a1");
    blocked.blocked = Some("waits for Story FLY-3 to merge".to_string());
    let snap = snapshot(vec![project("A", 0, vec![blocked, story("a2")])]);
    let actions = plan(&snap, now(), &Limits::default());
    assert_eq!(
        actions,
        [
            Action::Skip {
                story_id: "a1".into(),
                reason: "waits for Story FLY-3 to merge".into()
            },
            Action::Start {
                project_id: "A".into(),
                story_id: "a2".into()
            },
        ]
    );
}

#[test]
fn plan_never_starts_a_prepare_only_story() {
    let mut prepare = story("a1");
    prepare.prepare_only = true;
    let snap = snapshot(vec![project("A", 0, vec![prepare])]);
    assert_eq!(
        plan(&snap, now(), &Limits::default()),
        [Action::Skip {
            story_id: "a1".into(),
            reason: PREPARE_ONLY_REASON.into()
        }]
    );
}

#[test]
fn plan_is_the_same_plan_for_the_same_snapshot() {
    let snap = snapshot(vec![
        project("B", 0, stories("b", 3)),
        project("A", 1, stories("a", 3)),
    ]);
    assert_eq!(
        plan(&snap, now(), &Limits::default()),
        plan(&snap, now(), &Limits::default())
    );
}

#[test]
fn plan_over_the_loaded_board_skips_a_blocked_ready_story_with_the_blocker_as_its_reason() {
    let (mut conn, human, project) = seeded_project();
    let blocker = new_story(&mut conn, &project.id, &human, "Blocker");
    let blocked = new_story(&mut conn, &project.id, &human, "Blocked");
    for s in [&blocker, &blocked] {
        set_story_state(&mut conn, &human, &s.id, StoryState::Ready).unwrap();
    }
    grant_epic(&mut conn, &human, &blocked.epic_id).unwrap();
    add_blocker(
        &mut conn,
        &human,
        &blocked.id,
        &Blocker::Story(blocker.id.clone()),
    )
    .unwrap();

    let snap = load_snapshot(&conn).unwrap();
    let actions = plan(&snap, now(), &Limits::default());

    let skipped: Vec<&Action> = actions
        .iter()
        .filter(|a| matches!(a, Action::Skip { story_id, .. } if *story_id == blocked.id))
        .collect();
    assert_eq!(skipped.len(), 1, "{actions:?}");
    match skipped[0] {
        Action::Skip { reason, .. } => assert!(reason.contains(&blocker.key), "{reason}"),
        _ => unreachable!(),
    }
    assert!(!started(&actions).contains(&blocked.id.as_str()));
}

fn in_review(id: &str) -> StoryView {
    StoryView {
        state: StoryState::InReview,
        corrected: false,
        landable: true,
        ..story(id)
    }
}

fn batching(stories: Vec<StoryView>, forming: Option<FormingBatch>) -> Snapshot {
    snapshot(vec![ProjectView {
        forming,
        ..project("p", 0, stories)
    }])
}

fn forming_since(minutes_ago: i64, ids: &[&str]) -> FormingBatch {
    FormingBatch {
        id: "batch-1".to_string(),
        opened_at: now() - jiff::SignedDuration::from_mins(minutes_ago),
        story_ids: ids.iter().map(|s| s.to_string()).collect(),
    }
}

fn batch_actions(actions: &[Action]) -> Vec<&Action> {
    actions
        .iter()
        .filter(|a| matches!(a, Action::FormBatch { .. } | Action::LandSingly { .. }))
        .collect()
}

fn form(batch_id: Option<&str>, ids: &[&str], close: bool) -> Action {
    Action::FormBatch {
        project_id: "p".to_string(),
        batch_id: batch_id.map(str::to_string),
        story_ids: ids.iter().map(|s| s.to_string()).collect(),
        close,
    }
}

#[test]
fn plan_closes_a_batch_at_four_stories() {
    let snap = batching(["a", "b", "c", "d", "e"].map(in_review).to_vec(), None);
    let actions = plan(&snap, now(), &Limits::default());
    assert_eq!(
        batch_actions(&actions),
        vec![&form(None, &["a", "b", "c", "d"], true)]
    );
}

#[test]
fn plan_tops_up_a_forming_batch_and_closes_it_when_it_reaches_four() {
    let snap = batching(
        ["a", "b", "c", "d"].map(in_review).to_vec(),
        Some(forming_since(1, &["a", "b"])),
    );
    let actions = plan(&snap, now(), &Limits::default());
    assert_eq!(
        batch_actions(&actions),
        vec![&form(Some("batch-1"), &["c", "d"], true)]
    );
}

#[test]
fn plan_keeps_a_batch_with_fewer_stories_open_until_ten_minutes_pass() {
    let early = batching(
        ["a", "b"].map(in_review).to_vec(),
        Some(forming_since(9, &["a"])),
    );
    assert_eq!(
        batch_actions(&plan(&early, now(), &Limits::default())),
        vec![&form(Some("batch-1"), &["b"], false)]
    );
    let waiting = batching(vec![in_review("a")], Some(forming_since(9, &["a"])));
    assert!(batch_actions(&plan(&waiting, now(), &Limits::default())).is_empty());
}

#[test]
fn plan_closes_a_batch_with_fewer_stories_ten_minutes_after_its_first_joined() {
    let snap = batching(
        ["a", "b"].map(in_review).to_vec(),
        Some(forming_since(10, &["a"])),
    );
    assert_eq!(
        batch_actions(&plan(&snap, now(), &Limits::default())),
        vec![&form(Some("batch-1"), &["b"], true)]
    );
    let alone = batching(vec![in_review("a")], Some(forming_since(11, &["a"])));
    assert_eq!(
        batch_actions(&plan(&alone, now(), &Limits::default())),
        vec![&form(Some("batch-1"), &[], true)]
    );
}

#[test]
fn plan_opens_a_batch_for_the_first_story_and_leaves_it_open() {
    let snap = batching(vec![in_review("a")], None);
    assert_eq!(
        batch_actions(&plan(&snap, now(), &Limits::default())),
        vec![&form(None, &["a"], false)]
    );
}

#[test]
fn plan_never_batches_a_wide_or_prepare_only_story_or_one_whose_checks_did_not_pass() {
    let wide = StoryView {
        lane: Some(RiskLane::Wide),
        ..in_review("wide")
    };
    let prepare_only = StoryView {
        prepare_only: true,
        ..in_review("prepare")
    };
    let red = StoryView {
        corrected: false,
        landable: false,
        ..in_review("red")
    };
    let ungranted = StoryView {
        granted: false,
        ..in_review("ungranted")
    };
    let snap = batching(
        vec![wide, prepare_only, red, ungranted, in_review("fine")],
        None,
    );
    assert_eq!(
        batch_actions(&plan(&snap, now(), &Limits::default())),
        vec![&form(None, &["fine"], false)]
    );
}

#[test]
fn plan_lands_a_project_with_no_forge_and_no_command_one_story_at_a_time() {
    let mut snap = batching(["a", "b"].map(in_review).to_vec(), None);
    snap.projects[0].landing = LandingKind::Single;
    assert_eq!(
        batch_actions(&plan(&snap, now(), &Limits::default())),
        vec![&Action::LandSingly {
            project_id: "p".to_string(),
            story_id: "a".to_string()
        }]
    );
}

#[test]
fn plan_over_the_loaded_board_reads_a_project_with_a_forge_as_batching() {
    let (conn, _human, project) = seeded_project();
    let kind = |conn: &rusqlite::Connection| load_snapshot(conn).unwrap().projects[0].landing;
    assert_eq!(kind(&conn), LandingKind::Single);
    let remotes = std::collections::HashMap::from([(
        project.id.clone(),
        "https://github.com/acme/app.git".to_string(),
    )]);
    let snap =
        flywheel_core::autopilot::snapshot::load_snapshot_with_remotes(&conn, &remotes).unwrap();
    assert_eq!(snap.projects[0].landing, LandingKind::Batch);
}

#[test]
fn plan_skips_a_paused_projects_granted_ready_stories_and_starts_the_others() {
    let mut paused = project("A", 1, stories("a", 2));
    paused.paused = true;
    paused.stories[1].granted = false;
    let snap = snapshot(vec![paused, project("B", 0, stories("b", 1))]);

    let actions = plan(&snap, now(), &Limits::default());

    assert_eq!(started(&actions), ["b1"]);
    let skips: Vec<_> = actions
        .iter()
        .filter(|a| matches!(a, Action::Skip { .. }))
        .collect();
    assert_eq!(
        skips,
        [&Action::Skip {
            story_id: "a1".to_string(),
            reason: "paused".to_string()
        }]
    );
}

#[test]
fn a_paused_projects_running_sessions_still_count_against_the_fleet_cap() {
    let mut paused = project("A", 3, Vec::new());
    paused.paused = true;
    let snap = snapshot(vec![paused, project("B", 0, stories("b", 3))]);

    assert_eq!(started(&plan(&snap, now(), &Limits::default())), ["b1"]);
}
