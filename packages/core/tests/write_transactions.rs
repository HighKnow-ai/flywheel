//! A write transaction on the run path waits for another connection's write lock. A deferred one
//! that read first fails at once with SQLITE_BUSY when the other connection commits before the
//! first write, and `busy_timeout` does not help.

mod common;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use common::{new_story, seeded_git_project, with_scratch_worktree_root};
use flywheel_core::domain::session::{close_session, start_session, SessionStatus};
use flywheel_core::domain::session_summary::create_summary;
use flywheel_core::domain::write_transaction;
use rusqlite::Connection;

const MINE: &str = "INSERT INTO settings (key, value, updated_by, updated_at)
    SELECT 'mine', '1', id, '2026-01-01T00:00:00+00:00' FROM actors LIMIT 1";

fn commit_after_the_other_connection_reads(db_path: &std::path::Path) -> thread::JoinHandle<()> {
    let other = Connection::open(db_path).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    other
        .execute(
            "INSERT OR REPLACE INTO settings (key, value, updated_by, updated_at)
             SELECT 'race', hex(randomblob(4)), id, '2026-01-01T00:00:00+00:00' FROM actors LIMIT 1",
            [],
        )
        .unwrap();
    let (held, wait) = mpsc::channel();
    let handle = thread::spawn(move || {
        held.send(()).unwrap();
        thread::sleep(Duration::from_millis(500));
        other.execute_batch("COMMIT").unwrap();
    });
    wait.recv().unwrap();
    handle
}

#[test]
fn a_deferred_read_then_write_fails_without_waiting_and_a_write_transaction_waits() {
    let (mut conn, _actor, _project, _repo) = seeded_git_project();
    let path = conn.path().unwrap().to_owned();
    let path = std::path::Path::new(&path);

    let committer = commit_after_the_other_connection_reads(path);
    let tx = conn.transaction().unwrap();
    tx.query_row("SELECT COUNT(*) FROM actors", [], |r| r.get::<_, i64>(0))
        .unwrap();
    let deferred = tx.execute(MINE, []);
    drop(tx);
    committer.join().unwrap();
    let busy = deferred.expect_err("the deferred upgrade is refused");
    assert!(busy.to_string().contains("locked"), "{busy}");

    let committer = commit_after_the_other_connection_reads(path);
    let tx = write_transaction(&mut conn).expect("the write lock is waited for");
    tx.query_row("SELECT COUNT(*) FROM actors", [], |r| r.get::<_, i64>(0))
        .unwrap();
    tx.execute(MINE, []).unwrap();
    tx.commit().unwrap();
    committer.join().unwrap();
}

#[test]
fn the_summary_and_the_close_wait_for_a_commit_in_between() {
    with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, _repo) = seeded_git_project();
        let story = new_story(&mut conn, &project.id, &actor, "Contended");
        let run = start_session(&mut conn, &story.id, "acceptEdits", &actor).unwrap();
        let path = conn.path().unwrap().to_owned();

        let committer = commit_after_the_other_connection_reads(std::path::Path::new(&path));
        create_summary(&mut conn, &run.id, "know", "decided").expect("the summary waits");
        committer.join().unwrap();

        let committer = commit_after_the_other_connection_reads(std::path::Path::new(&path));
        close_session(&mut conn, &run.id, SessionStatus::Failed, None, None, None)
            .expect("the close waits");
        committer.join().unwrap();
    });
}
