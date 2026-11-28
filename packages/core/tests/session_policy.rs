//! The session policy (ADR 48): one answer, Ask, Deny or Park, for each request a session reports,
//! keyed by the session's kind and mode; Parked on the Story; the rate-limit facts per project.

mod common;

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::domain::authority::{grant_epic, AUTOPILOT_ACTOR_ID};
use flywheel_core::domain::rate_limit::{facts_for_project, record_event};
use flywheel_core::domain::session_kind::SessionKind;
use flywheel_core::domain::session_policy::{
    decide, parked_reason, report_request, Answer, Mode, Reported, Request,
};
use flywheel_core::domain::story::{set_story_state, StoryState};
use flywheel_core::launch::{launch, Intent, LaunchPort, Launched};
use rusqlite::Connection;
use std::collections::HashMap;

struct QuietPort;

impl LaunchPort for QuietPort {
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
        Ok(())
    }
}

/// A Story launched in `mode`, and the session that launch started.
fn launched(mode: Mode) -> (Connection, String, String, tempfile::TempDir) {
    let (mut conn, actor, project, repo) = seeded_git_project();
    let story = new_story(&mut conn, &project.id, &actor, "Policy");
    set_story_state(&mut conn, &actor, &story.id, StoryState::Ready).unwrap();
    if mode == Mode::Unattended {
        grant_epic(&mut conn, &actor, &story.epic_id).unwrap();
    }
    let Launched(outcome) = launch(
        &mut conn,
        &mut QuietPort,
        &story.id,
        Intent::Start { instruction: "" },
        mode,
    )
    .expect("the Story launches");
    (conn, story.id, outcome.run_id, repo)
}

#[test]
fn the_policy_table_answers_each_kind_mode_and_request() {
    let table = [
        (SessionKind::Story, Mode::Attended, Answer::Ask),
        (SessionKind::Story, Mode::Unattended, Answer::Park),
        (SessionKind::Shaping, Mode::Attended, Answer::Deny),
        (SessionKind::Shaping, Mode::Unattended, Answer::Deny),
    ];
    for (kind, mode, expected) in table {
        for request in Request::ALL {
            assert_eq!(
                decide(kind, mode, request),
                expected,
                "{kind:?} {mode:?} {request:?}"
            );
        }
    }
}

#[test]
fn an_unattended_request_parks_its_story_with_the_request_as_the_reason() {
    with_scratch_worktree_root(|_| {
        let (mut conn, story_id, run_id, _repo) = launched(Mode::Unattended);

        let reported = report_request(
            &mut conn,
            &run_id,
            "Bash",
            Some(r#"{"command":"git push origin main"}"#),
            Some("default-branch-push"),
        )
        .unwrap();

        let Reported::Parked(parked) = reported else {
            panic!("an unattended request parks: {reported:?}");
        };
        assert_eq!(parked.story_id, story_id);
        assert_eq!(
            parked_reason(&conn, &story_id).unwrap().as_deref(),
            Some("Asked to run Bash (default-branch-push): git push origin main")
        );
        let pending: i64 = conn
            .query_row("SELECT COUNT(*) FROM permission_requests", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pending, 0, "no card is raised for a parked request");
        let (actor, grant): (String, Option<String>) = conn
            .query_row(
                "SELECT actor_id, json_extract(payload, '$.grant_id') FROM events WHERE event_type = 'story.parked'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actor, AUTOPILOT_ACTOR_ID);
        assert!(grant.is_some(), "the park traces back to the grant");
    });
}

#[test]
fn an_attended_request_asks_and_parks_nothing() {
    with_scratch_worktree_root(|_| {
        let (mut conn, story_id, run_id, _repo) = launched(Mode::Attended);
        let reported = report_request(&mut conn, &run_id, "Bash", Some("{}"), None).unwrap();
        assert_eq!(reported, Reported::Ask);
        assert_eq!(parked_reason(&conn, &story_id).unwrap(), None);
    });
}

/// A standing "always allow" rule for `tool` and `pattern` in the project of `run_id`.
fn always_allow(conn: &mut Connection, run_id: &str, tool: &str, pattern: &str) {
    let project_id: String = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1",
            [run_id],
            |r| r.get(0),
        )
        .unwrap();
    let actor = flywheel_core::domain::session::agent_actor_id(conn).unwrap();
    flywheel_core::domain::permission_rule::upsert_rule(conn, &project_id, tool, pattern, &actor)
        .unwrap();
}

#[test]
fn an_unattended_request_a_standing_rule_allows_is_allowed_and_parks_nothing() {
    for mode in Mode::ALL {
        with_scratch_worktree_root(|_| {
            let (mut conn, story_id, run_id, _repo) = launched(mode);
            always_allow(&mut conn, &run_id, "Bash", "npm test:*");

            let reported = report_request(
                &mut conn,
                &run_id,
                "Bash",
                Some(r#"{"command":"npm test --silent"}"#),
                None,
            )
            .unwrap();

            let Reported::Allowed(rule) = reported else {
                panic!("{mode:?}: a covered request is allowed: {reported:?}");
            };
            assert_eq!(
                (rule.tool.as_str(), rule.pattern.as_str()),
                ("Bash", "npm test:*")
            );
            assert_eq!(parked_reason(&conn, &story_id).unwrap(), None, "{mode:?}");
        });
    }
}

#[test]
fn an_unattended_request_no_standing_rule_covers_parks_the_story() {
    with_scratch_worktree_root(|_| {
        let (mut conn, story_id, run_id, _repo) = launched(Mode::Unattended);
        always_allow(&mut conn, &run_id, "Bash", "npm test:*");

        let reported = report_request(
            &mut conn,
            &run_id,
            "Bash",
            Some(r#"{"command":"rm -rf build"}"#),
            None,
        )
        .unwrap();

        assert!(matches!(reported, Reported::Parked(_)), "{reported:?}");
        assert!(parked_reason(&conn, &story_id).unwrap().is_some());
    });
}

#[test]
fn a_destructive_request_is_never_auto_allowed_in_either_mode() {
    for mode in Mode::ALL {
        with_scratch_worktree_root(|_| {
            let (mut conn, story_id, run_id, _repo) = launched(mode);
            // `upsert_rule` refuses this rule, so a row written by hand is the worst case.
            conn.execute(
                "INSERT INTO permission_rules (id, project_id, tool, pattern, created_by, created_at)
                 SELECT '01HZZZZZZZZZZZZZZZZZZZZZZZ', project_id, 'Bash', 'git push:*', ?2, '2026-11-28T00:00:00Z'
                   FROM sessions WHERE id = ?1",
                rusqlite::params![
                    run_id,
                    flywheel_core::domain::session::agent_actor_id(&conn).unwrap()
                ],
            )
            .unwrap();

            let reported = report_request(
                &mut conn,
                &run_id,
                "Bash",
                Some(r#"{"command":"git push origin main"}"#),
                Some("default-branch-push"),
            )
            .unwrap();

            match mode {
                Mode::Attended => assert_eq!(reported, Reported::Ask),
                Mode::Unattended => {
                    assert!(matches!(reported, Reported::Parked(_)), "{reported:?}");
                    assert!(parked_reason(&conn, &story_id).unwrap().is_some());
                }
            }
        });
    }
}

#[test]
fn a_shaping_session_is_denied_even_where_a_standing_rule_covers_the_call() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &actor, "Shaped");
        let shaping = flywheel_core::domain::session::start_shaping_session(
            &mut conn,
            &flywheel_core::domain::session::ShapingSubject::Epic(story.epic_id.clone()),
            SessionKind::Shaping.launch_policy().permission_mode,
            &actor,
        )
        .unwrap();
        flywheel_core::domain::permission_rule::upsert_rule(
            &mut conn,
            &project.id,
            "Bash",
            "ls:*",
            &actor,
        )
        .unwrap();

        let reported = report_request(
            &mut conn,
            &shaping.id,
            "Bash",
            Some(r#"{"command":"ls"}"#),
            None,
        )
        .unwrap();

        assert_eq!(reported, Reported::Deny);
    });
}

#[test]
fn a_new_session_on_a_parked_story_ends_the_parking() {
    with_scratch_worktree_root(|_| {
        let (mut conn, story_id, run_id, _repo) = launched(Mode::Unattended);
        report_request(&mut conn, &run_id, "Bash", Some("{}"), None).unwrap();
        flywheel_core::domain::session::close_session(
            &mut conn,
            &run_id,
            flywheel_core::domain::session::SessionStatus::Failed,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(parked_reason(&conn, &story_id).unwrap().is_some());

        launch(
            &mut conn,
            &mut QuietPort,
            &story_id,
            Intent::Resume { note: "go on" },
            Mode::Attended,
        )
        .expect("the Developer resumes a parked Story");
        assert_eq!(parked_reason(&conn, &story_id).unwrap(), None);
    });
}

#[test]
fn rate_limit_facts_are_stored_per_project_and_limit_type_and_the_latest_wins() {
    with_scratch_worktree_root(|_| {
        let (conn, _story, run_id, _repo) = launched(Mode::Attended);
        let project_id: String = conn
            .query_row(
                "SELECT project_id FROM sessions WHERE id = ?1",
                [&run_id],
                |r| r.get(0),
            )
            .unwrap();

        let rejected = serde_json::json!({
            "type": "rate_limit", "status": "rejected", "rateLimitType": "five_hour",
            "utilization": 1.0, "resetsAt": 1791538200,
        });
        assert!(record_event(&conn, &run_id, &rejected).unwrap());
        let weekly = serde_json::json!({
            "type": "rate_limit", "status": "allowed_warning", "rateLimitType": "seven_day",
            "utilization": 0.81, "resetsAt": 1790596800,
        });
        record_event(&conn, &run_id, &weekly).unwrap();
        let reading_without_status = serde_json::json!({ "type": "rate_limit" });
        assert!(!record_event(&conn, &run_id, &reading_without_status).unwrap());

        let facts = facts_for_project(&conn, &project_id).unwrap();
        let summary: Vec<_> = facts
            .iter()
            .map(|f| {
                (
                    f.limit_type.as_str(),
                    f.status.as_str(),
                    f.utilization,
                    f.resets_at.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "five_hour",
                    "rejected",
                    Some(1.0),
                    Some("2026-10-09T09:30:00+00:00")
                ),
                (
                    "seven_day",
                    "allowed_warning",
                    Some(0.81),
                    Some("2026-09-28T12:00:00+00:00")
                ),
            ]
        );

        let reopened = serde_json::json!({ "status": "allowed", "rateLimitType": "five_hour" });
        record_event(&conn, &run_id, &reopened).unwrap();
        let facts = facts_for_project(&conn, &project_id).unwrap();
        assert_eq!(facts[0].status, "allowed");
        assert_eq!(
            facts[0].resets_at, None,
            "a later reading replaces the whole fact"
        );
    });
}

#[test]
fn only_the_answer_ask_raises_a_card_and_a_parked_session_ends_on_purpose() {
    with_scratch_worktree_root(|_| {
        let (mut conn, _story_id, run_id, _repo) = launched(Mode::Unattended);
        let agent = flywheel_core::domain::session::agent_actor_id(&conn).unwrap();
        let refused = flywheel_core::domain::permission_request::create_pending_request(
            &mut conn,
            &run_id,
            "Bash",
            Some("{}"),
            &agent,
            None,
        )
        .expect_err("an unattended session never gets a card");
        assert!(format!("{refused:#}").contains("not Ask"), "{refused:#}");

        report_request(&mut conn, &run_id, "Bash", Some("{}"), None).unwrap();
        let tx = conn.transaction().unwrap();
        flywheel_core::domain::session::interrupt_session_in_tx(&tx, &run_id, AUTOPILOT_ACTOR_ID)
            .unwrap();
        tx.commit().unwrap();
        let ending: String = conn
            .query_row(
                "SELECT ending_reason FROM sessions WHERE id = ?1",
                [&run_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ending, "ended_without_hand_off");
    });
}

fn source(relative: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_places_that_hold_a_request_obey_the_policy_and_hold_no_rule_of_their_own() {
    for obeying in [
        "core/src/domain/permission_request.rs",
        "core/src/domain/session_ending.rs",
        "desktop/src-tauri/src/commands/session.rs",
    ] {
        assert!(
            source(obeying).contains("session_policy::"),
            "{obeying} asks the policy"
        );
    }
    let shim: String = source("shim/src/main.rs")
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        shim.contains("flywheel_core::destructive"),
        "the shim's list is the core's"
    );
    for category in flywheel_core::destructive::DestructiveCategory::all() {
        assert!(
            !shim.contains(&format!("\"{}\"", category.as_str())),
            "the shim names no Gated category of its own: {}",
            category.as_str()
        );
    }
    let sidecar = source("sidecar/src/mcp-permission-server.ts");
    for word in ["unattended", "attended", "park"] {
        assert!(
            !sidecar.to_lowercase().contains(word),
            "the sidecar decides nothing by mode: {word:?}"
        );
    }
}
