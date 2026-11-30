//! The Conventions' findings are one more signal of the retro pass (issues #2119, #2111): a breach the
//! project's ADRs show becomes one cited learning-edge Proposal, and a Convention turned off adds none.

mod common;

use std::path::Path;

use common::seeded_git_project;
use flywheel_core::domain::convention::{discover_conventions, set_convention_enabled, Convention};
use flywheel_core::domain::proposal::{pending_proposals, reject_proposal};
use flywheel_core::domain::retro::{is_learning_edge, run_due};
use flywheel_core::timestamp::now_rfc3339;

fn write(repo: &Path, rel: &str, text: &str) {
    let path = repo.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn project_with_two_breaches() -> (rusqlite::Connection, String, String, tempfile::TempDir) {
    let (mut conn, actor, project, repo) = seeded_git_project();
    write(
        repo.path(),
        "docs/adr/0001-bare.md",
        "# Bare\n\nNothing named.\n",
    );
    write(
        repo.path(),
        "docs/adr/0002-lost.md",
        "# Lost\n\n## Enforced by\n\n- `tests/gone.rs` `x`\n",
    );
    discover_conventions(&mut conn, &project.id).unwrap();
    (conn, actor, project.id, repo)
}

#[test]
fn a_decision_without_a_test_reaches_the_retro_pass_as_one_cited_proposal() {
    let (mut conn, _actor, project_id, _repo) = project_with_two_breaches();

    let passes = run_due(&mut conn, &project_id, &now_rfc3339()).unwrap();

    assert_eq!(passes[0].proposals.len(), 1, "one signal per Convention");
    let proposals = pending_proposals(&conn, &project_id).unwrap();
    assert!(is_learning_edge(&proposals[0].payload));
    assert_eq!(
        proposals[0].payload["signature"],
        "convention:decision_test"
    );
    let cited: Vec<&str> = proposals[0].payload["citations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert_eq!(cited, ["docs/adr/0001-bare.md", "docs/adr/0002-lost.md"]);
}

#[test]
fn a_convention_turned_off_adds_no_signal() {
    let (mut conn, actor, project_id, _repo) = project_with_two_breaches();
    set_convention_enabled(
        &mut conn,
        &actor,
        &project_id,
        Convention::DecisionTest,
        false,
    )
    .unwrap();

    let passes = run_due(&mut conn, &project_id, &now_rfc3339()).unwrap();

    assert!(passes[0].proposals.is_empty());
}

#[test]
fn a_rejected_convention_signal_is_not_filed_again() {
    let (mut conn, actor, project_id, _repo) = project_with_two_breaches();
    run_due(&mut conn, &project_id, &now_rfc3339()).unwrap();
    let pending = pending_proposals(&conn, &project_id).unwrap();
    reject_proposal(&mut conn, &actor, &pending[0].id, Some("known")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));

    let later = flywheel_core::timestamp::format_rfc3339(
        jiff::Timestamp::now()
            .checked_add(jiff::SignedDuration::from_hours(24 * 8))
            .unwrap(),
    );
    let passes = run_due(&mut conn, &project_id, &later).unwrap();

    assert!(passes[0].proposals.is_empty());
}
