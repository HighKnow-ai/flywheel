//! Onboarding (#2119, decision #2092): the dry run writes nothing, Accept applies exactly what the
//! report listed, a second dry run lists nothing new, and only the Developer accepts.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::seeded_git_project;
use flywheel_core::domain::actor::system_actor;
use flywheel_core::domain::adapter_config::ADAPTER_FILE;
use flywheel_core::domain::issue_mirror::{set_settings, MirrorSettings};
use flywheel_core::domain::onboarding::{
    accept_onboarding, dry_run, inputs, read_outside, AdapterProbe, Inputs, Outside,
};
use flywheel_core::issue_forge::fake::FakeIssueForge;
use rusqlite::Connection;

const ADAPTER: &str =
    r#"{"version":1,"entry":"hk adapter","landing":"hk adapter land","lane":"hk adapter lane"}"#;

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success(), "git {args:?}");
}

struct FakeProbe {
    lane_fails: bool,
    entry_out: &'static str,
}

const ENTRY_JSON: &str = "{\"ops\":[\"land\",\"lane\"]}";

impl AdapterProbe for FakeProbe {
    fn run(&self, _repo: &Path, line: &str) -> Result<String, String> {
        if line.starts_with("command -v") {
            Ok(String::new())
        } else if line.starts_with("hk adapter lane") {
            if self.lane_fails {
                Err("ended with exit status 2".into())
            } else {
                Ok("{\"lane\":\"one-way\",\"rule\":\"adapter file\"}\n".into())
            }
        } else {
            Ok(self.entry_out.into())
        }
    }
}

struct Fixture {
    conn: Connection,
    actor: String,
    inputs: Inputs,
    _repo: tempfile::TempDir,
    hooks: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let (mut conn, actor, project, repo) = seeded_git_project();
    let path = repo.path();
    std::fs::create_dir_all(path.join(".flywheel")).unwrap();
    std::fs::write(path.join(ADAPTER_FILE), ADAPTER).unwrap();
    std::fs::write(path.join("lefthook.yml"), "pre-push: {}\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "adapter"]);
    let settings = MirrorSettings {
        enabled: true,
        repo: Some("acme/app".into()),
        forge_login: Some("cyril".into()),
        automation_logins: vec![],
    };
    set_settings(&mut conn, &actor, &project.id, &settings).unwrap();
    let inputs = inputs(&conn, &project.id).unwrap();
    Fixture {
        conn,
        actor,
        inputs,
        _repo: repo,
        hooks: tempfile::tempdir().unwrap(),
    }
}

fn forge() -> FakeIssueForge {
    let forge = FakeIssueForge::new(100);
    forge.opened_by("cyril", "Fix the tooltip", "It clips.");
    let epic = forge.opened_by("cyril", "Ship it", "Plan.\n\n- [ ] one\n- [ ] two\n");
    let reminder = forge.opened_by("cyril", "Renew the domain", "pay");
    forge.edited_on_forge(reminder, |i| i.labels.push("ready-for-human".into()));
    let _ = epic;
    forge
}

fn outside(f: &Fixture, lane_fails: bool) -> Outside {
    outside_with_entry(f, lane_fails, ENTRY_JSON)
}

fn outside_with_entry(f: &Fixture, lane_fails: bool, entry_out: &'static str) -> Outside {
    read_outside(
        &f.inputs,
        &forge(),
        &FakeProbe {
            lane_fails,
            entry_out,
        },
    )
}

fn entry_line(report: &flywheel_core::domain::onboarding::OnboardingReport) -> (bool, String) {
    let line = report
        .adapter
        .self_test
        .iter()
        .find(|l| l.name.starts_with("entry"))
        .unwrap();
    (line.ok, line.detail.clone())
}

#[test]
fn an_entry_that_prints_build_noise_before_its_json_passes_the_self_test() {
    let f = fixture();
    let noisy = "turbo 2.0\n• Packages in scope: api\n{\"ops\":[\"land\"]}\n";
    let report = dry_run(&f.conn, &f.inputs, &outside_with_entry(&f, false, noisy)).unwrap();
    assert_eq!(entry_line(&report), (true, "printed JSON".to_string()));
}

#[test]
fn an_entry_that_prints_no_json_object_fails_the_self_test() {
    let f = fixture();
    for out in ["turbo 2.0\nBuild done\n", "[1,2]\n", "42\n", ""] {
        let report = dry_run(&f.conn, &f.inputs, &outside_with_entry(&f, false, out)).unwrap();
        assert_eq!(
            entry_line(&report),
            (false, "printed no JSON".to_string()),
            "{out:?}"
        );
    }
}

fn write_hooks(dir: &Path) -> impl Fn(&str) -> anyhow::Result<PathBuf> + '_ {
    move |_| Ok(dir.to_path_buf())
}

/// Every table's row count, and the project's own row.
fn snapshot(conn: &Connection) -> String {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut out = String::new();
    for t in tables {
        let n: i64 = conn
            .query_row(&format!("SELECT count(*) FROM \"{t}\""), [], |r| r.get(0))
            .unwrap();
        out.push_str(&format!("{t}={n};"));
    }
    let row: String = conn
        .query_row(
            "SELECT landing_mode || coalesce(landing_command,'') || coalesce(lane_command,'') || default_branch FROM projects",
            [],
            |r| r.get(0),
        )
        .unwrap();
    out + &row
}

#[test]
fn the_dry_run_shows_each_section_and_writes_nothing() {
    let f = fixture();
    let before = snapshot(&f.conn);
    let report = dry_run(&f.conn, &f.inputs, &outside(&f, true)).unwrap();

    assert_eq!(snapshot(&f.conn), before);
    assert_eq!(report.adapter.state, "found");
    assert!(report.adapter.pending);
    let failed: Vec<_> = report.adapter.self_test.iter().filter(|l| !l.ok).collect();
    assert_eq!(failed.len(), 1);
    assert!(failed[0].name.contains("lane"));
    assert!(!report.sandbox.rows.is_empty());
    assert_eq!(report.hooks.manager, "lefthook");
    assert!(report.hooks.pending);
    assert!(report.conventions.lines.iter().all(|l| l.pending));
    let mut numbers: Vec<_> = report
        .adoption
        .iter()
        .map(|a| (a.number, a.skipped))
        .collect();
    numbers.sort();
    assert_eq!(numbers, [(100, false), (101, false), (102, true)]);
    assert!(report.adoption[2].becomes.contains("ready-for-human"));
    assert!(!report.nothing_new);
}

#[test]
fn accept_applies_what_the_report_listed_and_a_second_dry_run_lists_nothing() {
    let mut f = fixture();
    let out = outside(&f, false);
    let report = dry_run(&f.conn, &f.inputs, &out).unwrap();

    let write = write_hooks(f.hooks.path());
    let accepted = accept_onboarding(
        &mut f.conn,
        &f.actor,
        &f.inputs,
        &out,
        &report.digest,
        &write,
    )
    .unwrap();
    assert!(accepted.summary.contains("Conventions"));

    let count = |sql: &str| -> i64 { f.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(count("SELECT count(*) FROM project_conventions"), 2);
    assert_eq!(count("SELECT count(*) FROM issue_adoptions"), 3);
    assert_eq!(
        count(
            "SELECT count(*) FROM stories WHERE prepare_only = 1 AND title LIKE 'Wire Flywheel%'"
        ),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM projects WHERE landing_command = 'hk adapter land' AND lane_command = 'hk adapter lane'"),
        1
    );
    assert_eq!(
        count("SELECT count(*) FROM onboarding_acceptances WHERE digest <> ''"),
        1
    );

    let again = dry_run(&f.conn, &f.inputs, &outside(&f, false)).unwrap();
    assert!(again.nothing_new, "{again:?}");
    assert!(again.adoption.is_empty());
}

#[test]
fn an_actor_that_is_not_the_developer_is_refused_and_nothing_is_applied() {
    let mut f = fixture();
    let out = outside(&f, false);
    let report = dry_run(&f.conn, &f.inputs, &out).unwrap();
    let system = system_actor(&f.conn).unwrap().id;
    let before = snapshot(&f.conn);

    let write = write_hooks(f.hooks.path());
    let refused = accept_onboarding(
        &mut f.conn,
        &system,
        &f.inputs,
        &out,
        &report.digest,
        &write,
    );

    assert!(refused.is_err());
    assert_eq!(snapshot(&f.conn), before);
}

#[test]
fn a_report_that_changed_since_it_was_shown_is_not_accepted() {
    let mut f = fixture();
    let out = outside(&f, false);
    let report = dry_run(&f.conn, &f.inputs, &out).unwrap();
    std::fs::remove_file(f._repo.path().join("lefthook.yml")).unwrap();
    std::fs::create_dir(f._repo.path().join(".husky")).unwrap();
    let before = snapshot(&f.conn);

    let write = write_hooks(f.hooks.path());
    let refused = accept_onboarding(
        &mut f.conn,
        &f.actor,
        &f.inputs,
        &out,
        &report.digest,
        &write,
    );

    assert!(refused.is_err());
    assert_eq!(snapshot(&f.conn), before);
}

#[test]
fn a_project_without_an_adapter_file_says_how_it_lands() {
    let f = fixture();
    git(f._repo.path(), &["rm", "-q", ADAPTER_FILE]);
    git(f._repo.path(), &["commit", "-q", "-m", "drop the adapter"]);
    let report = dry_run(&f.conn, &f.inputs, &outside(&f, false)).unwrap();
    assert_eq!(report.adapter.state, "absent");
    let note = report.adapter.note.unwrap();
    assert!(note.contains("pull request through the forge"), "{note}");

    let g = fixture();
    let found = dry_run(&g.conn, &g.inputs, &outside(&g, false)).unwrap();
    assert_eq!(found.adapter.note, None);
}

#[test]
fn a_default_branch_that_was_not_read_says_why() {
    let f = fixture();
    let report = dry_run(&f.conn, &f.inputs, &outside(&f, false)).unwrap();
    assert_eq!(report.branch.default_branch, None);
    let note = report.branch.note.unwrap();
    assert!(
        note.starts_with("The default branch was not read from origin:"),
        "{note}"
    );
}
