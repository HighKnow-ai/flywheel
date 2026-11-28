//! The Run ledger (ADR 47): one append-only table holds every verdict, and replaces `check_runs`.

mod common;

use flywheel_core::db::migration_sources;
use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::check::{
    current_result, record_check_run, set_check, CheckResult, CheckRunRecord,
};
use flywheel_core::domain::run_ledger::{
    append_correction, correction_count, handed_off_head, run_of_record, RunKind,
};
use rusqlite::{params, Connection};
use rusqlite_migration::{Migrations, M};

struct Fixture {
    conn: Connection,
    actor: String,
    project: String,
    story: String,
    check: String,
}

fn fixture() -> Fixture {
    let (mut conn, actor, project) = common::seeded_project();
    let story = common::new_story(&mut conn, &project.id, &actor, "Ledger").id;
    let criterion = create_criterion(&mut conn, &actor, &story, "It runs").unwrap();
    let check = set_check(&mut conn, &actor, &criterion.id, "cargo test", None)
        .unwrap()
        .id;
    Fixture {
        conn,
        actor,
        project: project.id,
        story,
        check,
    }
}

fn run(f: &mut Fixture, result: CheckResult, commit: &str, started_at: &str) {
    record_check_run(
        &mut f.conn,
        &f.check,
        &CheckRunRecord {
            commit_sha: commit,
            result,
            exit_code: Some(0),
            output_tail: Some("tail"),
            // After the Check's last edit, so it counts.
            started_at,
            ended_at: started_at,
        },
    )
    .unwrap();
}

fn hand_off_at(f: &Fixture, head: &str, opened_at: &str) {
    f.conn
        .execute(
            "UPDATE reviews SET outcome = 'changes_requested', decided_by = ?2, decided_at = ?3 \
             WHERE story_id = ?1 AND outcome IS NULL",
            params![f.story, f.actor, opened_at],
        )
        .unwrap();
    f.conn
        .execute(
            "INSERT INTO reviews (id, project_id, story_id, opened_at, base_sha, head_sha, files, added, removed, open_tasks) \
             VALUES (?1, ?2, ?3, ?4, 'base', ?5, 1, 1, 0, 0)",
            params![flywheel_core::ids::new_id(), f.project, f.story, opened_at, head],
        )
        .unwrap();
}

#[test]
fn the_run_of_record_is_the_latest_check_rows_for_the_handed_off_head() {
    let mut f = fixture();
    run(&mut f, CheckResult::Failed, "aaa", "2999-01-01T00:00:00Z");
    run(&mut f, CheckResult::Passed, "aaa", "2999-01-02T00:00:00Z");
    run(&mut f, CheckResult::Failed, "bbb", "2999-01-03T00:00:00Z");
    hand_off_at(&f, "aaa", "2999-01-02T00:00:01Z");

    assert_eq!(
        handed_off_head(&f.conn, &f.story).unwrap().as_deref(),
        Some("aaa")
    );
    let rows = run_of_record(&f.conn, &f.story).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, RunKind::Check);
    assert_eq!(rows[0].verdict, "passed");
    assert_eq!(rows[0].head_sha.as_deref(), Some("aaa"));
    assert_eq!(rows[0].check_id.as_deref(), Some(f.check.as_str()));

    // A later hand-off at `bbb` moves the run of record with it.
    hand_off_at(&f, "bbb", "2999-01-03T00:00:01Z");
    let rows = run_of_record(&f.conn, &f.story).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].verdict, "failed");
}

#[test]
fn a_check_run_against_an_older_head_reads_stale_as_adr_0012_says() {
    let mut f = fixture();
    run(&mut f, CheckResult::Passed, "aaa", "2999-01-01T00:00:00Z");
    let current = current_result(&f.conn, &f.check).unwrap();
    assert_eq!(current.result, CheckResult::Passed);
    assert!(!current.is_stale(Some("aaa")));
    assert!(current.is_stale(Some("bbb")));
    assert!(!current.is_stale(None));
}

#[test]
fn a_migrated_check_run_reads_back_as_the_same_run_of_record() {
    let before = migration_sources()
        .into_iter()
        .take_while(|sql| !sql.contains("CREATE TABLE run_ledger"))
        .collect::<Vec<_>>();
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    Migrations::new(before.into_iter().map(M::up).collect())
        .to_latest(&mut conn)
        .unwrap();

    let (story, check) = seed_story_with_check(&conn);
    conn.execute(
        "INSERT INTO check_runs (id, check_id, commit_sha, result, exit_code, output_tail, started_at, ended_at) \
         VALUES ('01RUN00000000000000000000A', ?1, 'abc', 'timed_out', NULL, 'the tail', '2999-01-01T00:00:00Z', '2999-01-01T00:00:09Z')",
        params![check],
    )
    .unwrap();

    Migrations::new(migration_sources().into_iter().map(M::up).collect())
        .to_latest(&mut conn)
        .unwrap();

    let table: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_master WHERE name = 'check_runs'",
            [],
            |r| r.get(0),
        )
        .ok();
    assert_eq!(table, None, "check_runs is dropped");
    let current = current_result(&conn, &check).unwrap();
    assert_eq!(current.result, CheckResult::TimedOut);
    assert_eq!(current.commit_sha.as_deref(), Some("abc"));
    assert_eq!(current.output_tail.as_deref(), Some("the tail"));
    assert_eq!(current.started_at.as_deref(), Some("2999-01-01T00:00:00Z"));
    let (subject, kind, id): (String, String, String) = conn
        .query_row("SELECT subject_id, kind, id FROM run_ledger", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    assert_eq!(
        (subject, kind, id),
        (story, "check".into(), "01RUN00000000000000000000A".into())
    );
}

/// A Story with one criterion and its Check, written as plain rows: the schema before the ledger.
fn seed_story_with_check(conn: &Connection) -> (String, String) {
    let human = "01M21VR17C2SKYJMVH3P3DFJBW";
    let ts = "2026-01-01T00:00:00.000+00:00";
    let (project, milestone, epic, story, criterion, check) = (
        "01PROJECT0000000000000000B",
        "01MILESTONE000000000000000",
        "01EPIC0000000000000000000A",
        "01STORY000000000000000000A",
        "01CRITERION00000000000000A",
        "01CHECK000000000000000000A",
    );
    for sql in [
        format!("INSERT INTO projects (id, key_prefix, name, repo_path, default_branch, status, created_by, created_at) VALUES ('{project}', 'FLY', 'P', '/r', 'main', 'active', '{human}', '{ts}')"),
        format!("INSERT INTO milestones (id, project_id, title, state, rank, created_by, created_at, updated_at) VALUES ('{milestone}', '{project}', 'M', 'shaping', 'a', '{human}', '{ts}', '{ts}')"),
        format!("INSERT INTO epics (id, project_id, milestone_id, key, title, state, rank, created_by, created_at, updated_at) VALUES ('{epic}', '{project}', '{milestone}', 'FLY-E1', 'E', 'shaping', 'a', '{human}', '{ts}', '{ts}')"),
        format!("INSERT INTO stories (id, project_id, epic_id, key, title, state, rank, created_by, created_at, updated_at) VALUES ('{story}', '{project}', '{epic}', 'FLY-1', 'S', 'ready', 'a', '{human}', '{ts}', '{ts}')"),
        format!("INSERT INTO acceptance_criteria (id, story_id, statement, rank, created_by, created_at, updated_at) VALUES ('{criterion}', '{story}', 'c', 'a', '{human}', '{ts}', '{ts}')"),
        format!("INSERT INTO checks (id, criterion_id, command, timeout_secs, created_by, created_at, updated_at) VALUES ('{check}', '{criterion}', 'true', 600, '{human}', '{ts}', '{ts}')"),
    ] {
        conn.execute(&sql, []).unwrap();
    }
    (story.to_string(), check.to_string())
}

#[test]
fn no_statement_updates_or_deletes_a_ledger_row() {
    let mut f = fixture();
    run(&mut f, CheckResult::Passed, "aaa", "2999-01-01T00:00:00Z");
    append_correction(&f.conn, &f.actor, &f.story, Some("aaa"), "the Check failed").unwrap();

    for sql in [
        "UPDATE run_ledger SET verdict = 'failed'",
        "DELETE FROM run_ledger",
    ] {
        let err = f.conn.execute(sql, []).expect_err(sql).to_string();
        assert!(err.contains("append-only"), "{sql}: {err}");
    }
    let rows: i64 = f
        .conn
        .query_row("SELECT COUNT(*) FROM run_ledger", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
}

#[test]
fn the_correction_count_counts_correction_rows() {
    let mut f = fixture();
    run(&mut f, CheckResult::Failed, "aaa", "2999-01-01T00:00:00Z");
    assert_eq!(correction_count(&f.conn, &f.story).unwrap(), 0);
    for n in 1..=3 {
        append_correction(&f.conn, &f.actor, &f.story, Some("aaa"), "fix it").unwrap();
        assert_eq!(correction_count(&f.conn, &f.story).unwrap(), n);
    }
    let other = common::new_story(&mut f.conn, &f.project, &f.actor, "Other").id;
    assert_eq!(correction_count(&f.conn, &other).unwrap(), 0);
}
