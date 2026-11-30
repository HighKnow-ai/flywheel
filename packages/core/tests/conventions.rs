//! The default Conventions (#2119, decision #2104), against scratch repositories.

mod common;

use std::path::Path;
use std::process::Command;

use flywheel_core::domain::acceptance_criterion::create_criterion;
use flywheel_core::domain::actor::system_actor;
use flywheel_core::domain::check::set_check;
use flywheel_core::domain::convention::{
    conventions_for_project, discover_conventions, set_convention_enabled, Convention,
};
use flywheel_core::domain::convention_findings::{project_findings, story_findings, Finding};
use flywheel_core::domain::worktree::ensure_worktree;

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success(), "git {args:?}");
}

fn write(repo: &Path, rel: &str, text: &str) {
    let path = repo.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn kinds(findings: &[Finding]) -> Vec<(Convention, String)> {
    findings
        .iter()
        .map(|f| (f.convention, f.subject.clone()))
        .collect()
}

const EXISTS: fn(u64) -> Option<bool> = |n| Some(n < 100);

#[test]
fn a_criterion_without_a_check_is_a_finding_and_a_checked_one_is_not() {
    let (mut conn, actor, project, _repo) = common::seeded_git_project();
    discover_conventions(&mut conn, &project.id).unwrap();
    let story = common::new_story(&mut conn, &project.id, &actor, "Add login");
    let bare = create_criterion(&mut conn, &actor, &story.id, "It logs in.").unwrap();
    let checked = create_criterion(&mut conn, &actor, &story.id, "It logs out.").unwrap();
    set_check(&mut conn, &actor, &checked.id, "true", None).unwrap();

    let found = story_findings(&conn, &story.id, None, &EXISTS).unwrap();
    assert_eq!(kinds(&found), vec![(Convention::CriterionCheck, bare.id)]);
}

#[test]
fn a_commit_that_cites_no_issue_is_a_finding_and_a_cited_one_must_exist() {
    common::with_scratch_worktree_root(|_| {
        let (mut conn, actor, project, repo) = common::seeded_git_project();
        discover_conventions(&mut conn, &project.id).unwrap();
        let story = common::new_story(&mut conn, &project.id, &actor, "Add login");
        let worktree = ensure_worktree(&mut conn, &story.id, &actor).unwrap();
        let wt = Path::new(&worktree.path);
        git(wt, &["config", "user.email", "t@flywheel.test"]);
        git(wt, &["config", "user.name", "T"]);
        for (file, message) in [
            ("a", "feat: a\n\nRefs #7"),
            ("b", "feat: b"),
            ("c", "feat: c\n\nCloses #404"),
            ("d", "feat: d\n\nFlywheel-Story: FLY-1"),
        ] {
            write(wt, file, file);
            git(wt, &["add", file]);
            git(wt, &["commit", "-m", message]);
        }
        let _ = repo;

        let found = story_findings(
            &conn,
            &story.id,
            Some("Add login\n\nno issue here"),
            &EXISTS,
        )
        .unwrap();
        let messages: Vec<_> = found.iter().map(|f| f.message.as_str()).collect();
        assert_eq!(found.len(), 3, "{messages:?}");
        assert!(messages[0].starts_with("cites no issue"));
        assert_eq!(messages[1], "cites #404, which does not exist");
        assert_eq!(found[2].subject, "pull request");
    });
}

#[test]
fn a_repo_with_adrs_gets_decision_test_and_a_missing_test_is_a_finding() {
    let (mut conn, actor, project, repo) = common::seeded_git_project();
    let r = repo.path();
    write(r, "tests/real.rs", "fn the_rule_holds() {}\n");
    write(
        r,
        "docs/adr/0001-kept.md",
        "# Kept\n\n## Enforced by\n\n- `tests/real.rs` `the_rule_holds`\n",
    );
    write(
        r,
        "docs/adr/0002-lost.md",
        "# Lost\n\n## Enforced by\n\n- `tests/gone.rs` `x`\n",
    );
    write(r, "docs/adr/0003-bare.md", "# Bare\n\nNothing named.\n");
    write(
        r,
        "docs/adr/0004-renamed.md",
        "---\nenforced_by: [tests/real.rs:no_such_test]\n---\n# Renamed\n",
    );
    write(
        r,
        "docs/adr/0005-price.md",
        "---\nenforceable: false\nenforceable_reason: a price is the owner's call\n---\n# Price\n",
    );
    write(
        r,
        "docs/adr/0006-old.md",
        "---\nstatus: superseded\n---\n# Old\n",
    );

    let found = discover_conventions(&mut conn, &project.id).unwrap();
    assert_eq!(found.adr_folder.as_deref(), Some("docs/adr"));
    assert!(found
        .conventions
        .iter()
        .any(|c| c.convention == Convention::DecisionTest && c.enabled));
    assert_eq!(found.exemptions.len(), 1);
    assert_eq!(found.exemptions[0].adr, "docs/adr/0005-price.md");
    assert_eq!(
        found.exemptions[0].reason.as_deref(),
        Some("a price is the owner's call")
    );

    let findings = project_findings(&conn, &project.id).unwrap();
    let subjects: Vec<_> = findings.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(
        subjects,
        [
            "docs/adr/0002-lost.md",
            "docs/adr/0003-bare.md",
            "docs/adr/0004-renamed.md"
        ]
    );
    let _ = actor;
}

#[test]
fn a_repo_without_adrs_gets_no_decision_test() {
    let (mut conn, _actor, project, _repo) = common::seeded_git_project();
    let found = discover_conventions(&mut conn, &project.id).unwrap();
    assert_eq!(found.adr_folder, None);
    let held: Vec<_> = found.conventions.iter().map(|c| c.convention).collect();
    assert_eq!(
        held,
        [Convention::CriterionCheck, Convention::IssueArtefact]
    );
    assert!(project_findings(&conn, &project.id).unwrap().is_empty());
}

#[test]
fn turning_a_convention_off_silences_it_and_survives_a_new_discovery() {
    let (mut conn, actor, project, _repo) = common::seeded_git_project();
    discover_conventions(&mut conn, &project.id).unwrap();
    let story = common::new_story(&mut conn, &project.id, &actor, "Add login");
    create_criterion(&mut conn, &actor, &story.id, "It logs in.").unwrap();
    assert_eq!(
        story_findings(&conn, &story.id, None, &EXISTS)
            .unwrap()
            .len(),
        1
    );

    assert!(set_convention_enabled(
        &mut conn,
        &actor,
        &project.id,
        Convention::CriterionCheck,
        false
    )
    .unwrap());
    assert!(story_findings(&conn, &story.id, None, &EXISTS)
        .unwrap()
        .is_empty());
    discover_conventions(&mut conn, &project.id).unwrap();
    let held = conventions_for_project(&conn, &project.id).unwrap();
    assert!(!held[0].enabled);
    assert!(story_findings(&conn, &story.id, None, &EXISTS)
        .unwrap()
        .is_empty());
}

#[test]
fn only_the_developer_turns_a_convention_off() {
    let (mut conn, _actor, project, _repo) = common::seeded_git_project();
    discover_conventions(&mut conn, &project.id).unwrap();
    let system = system_actor(&conn).unwrap().id;
    assert!(set_convention_enabled(
        &mut conn,
        &system,
        &project.id,
        Convention::IssueArtefact,
        false
    )
    .is_err());
}
