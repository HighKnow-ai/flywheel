//! The real `gh` adapter of the Issue mirror against a stub `gh` on a private PATH (issue #2118).
//! Nothing reaches the network: the stub logs its arguments and answers from files.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use flywheel_core::forge::ForgeCli;
use flywheel_core::issue_forge::{
    CloseReason, GhIssueForge, IssueForge, MirrorTarget, Parent, Poll, MAX_POLL_PAGES, POLL_PAGE,
};

struct Stub {
    dir: tempfile::TempDir,
    cli: ForgeCli,
}

impl Stub {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display();
        let script = format!(
            r#"#!/bin/sh
PATH=/usr/bin:/bin
printf '%s\n' "$*" >> "{root}/calls.log"
case "$*" in
  *If-None-Match*) printf 'HTTP/2.0 304 Not Modified\r\n\r\n'; exit 1 ;;
  *"api -i"*"page="*) f="{root}/answer-$(printf '%s' "$*" | sed 's/.*page=//; s/[^0-9].*//').txt"
      if [ -f "$f" ]; then cat "$f"; else printf 'HTTP/2.0 200 OK\r\n\r\n[]'; fi ;;
  *"issue create"*) echo "https://github.com/acme/app/issues/42" ;;
  *"label create"*) echo "label already exists" >&2; exit 1 ;;
  *"api -X POST repos/acme/app/milestones"*)
      echo '{{"message":"Validation Failed","errors":[{{"code":"already_exists"}}]}}' >&2; exit 1 ;;
  *"--jq .id"*) echo 777 ;;
  *"issue close"*) echo "boom: not allowed" >&2; exit 1 ;;
esac
"#
        );
        let path = dir.path().join("gh");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        let cli = ForgeCli::with_search_path(dir.path());
        Self { dir, cli }
    }

    fn answer(&self, page: usize, etag: Option<&str>, issues: usize, first_number: usize) {
        let items: Vec<String> = (0..issues)
            .map(|n| {
                format!(
                    r#"{{"number":{},"title":"T{n}","body":"b","state":"open","labels":[{{"name":"flywheel:ready"}}],
                    "updated_at":"2026-01-01T00:00:{:02}Z","user":{{"login":"dev"}},
                    "milestone":{{"title":"Launch"}},"parent_issue_url":"https://api.github.com/repos/acme/app/issues/7"}}"#,
                    first_number + n,
                    n % 60
                )
            })
            .collect();
        let head = match etag {
            Some(etag) => format!("HTTP/2.0 200 OK\r\nEtag: {etag}\r\n\r\n"),
            None => "HTTP/2.0 200 OK\r\n\r\n".to_string(),
        };
        fs::write(
            self.dir.path().join(format!("answer-{page}.txt")),
            format!("{head}[{}]", items.join(",")),
        )
        .unwrap();
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn target(&self) -> MirrorTarget {
        MirrorTarget {
            repo: "acme/app".into(),
            workdir: PathBuf::from(self.dir.path()),
        }
    }
}

fn has(calls: &[String], parts: &[&str]) -> bool {
    calls.iter().any(|c| parts.iter().all(|p| c.contains(p)))
}

#[test]
fn the_adapter_makes_each_write_with_the_arguments_gh_expects() {
    let stub = Stub::new();
    let gh = GhIssueForge::new(&stub.cli);
    let t = stub.target();

    assert_eq!(
        gh.create_issue(&t, "Title", "Body", "flywheel:ready", Some("Launch"))
            .unwrap(),
        42
    );
    gh.edit_issue(&t, 42, "New", "Body2", "flywheel:merged", "flywheel:ready")
        .unwrap();
    gh.comment(&t, 42, "hello").unwrap();
    gh.reopen_issue(&t, 42).unwrap();
    gh.add_sub_issue(&t, 7, 42).unwrap();
    gh.remove_sub_issue(&t, 7, 42).unwrap();
    gh.set_milestone(&t, 42, Some("Launch")).unwrap();
    gh.set_milestone(&t, 42, None).unwrap();
    gh.ensure_label(&t, "flywheel:ready").unwrap();
    gh.ensure_milestone(&t, "Launch").unwrap();

    let calls = stub.calls();
    let all = calls.join("\n");
    assert!(
        has(
            &calls,
            &[
                "issue create",
                "--repo acme/app",
                "--title Title",
                "--label flywheel:ready",
                "--milestone Launch"
            ]
        ),
        "{all}"
    );
    assert!(
        has(
            &calls,
            &[
                "issue edit 42",
                "--add-label flywheel:merged",
                "--remove-label flywheel:ready"
            ]
        ),
        "{all}"
    );
    assert!(has(&calls, &["issue comment 42", "--body hello"]), "{all}");
    assert!(has(&calls, &["issue reopen 42"]), "{all}");
    assert!(
        has(
            &calls,
            &[
                "api -X POST repos/acme/app/issues/7/sub_issues",
                "sub_issue_id=777",
                "replace_parent=true"
            ]
        ),
        "{all}"
    );
    assert!(
        has(
            &calls,
            &[
                "api -X DELETE repos/acme/app/issues/7/sub_issue",
                "sub_issue_id=777"
            ]
        ),
        "{all}"
    );
    assert!(
        has(&calls, &["issue edit 42", "--milestone Launch"]),
        "{all}"
    );
    assert!(
        has(&calls, &["issue edit 42", "--remove-milestone"]),
        "{all}"
    );
}

#[test]
fn a_label_or_milestone_the_forge_already_has_is_not_an_error_and_a_refused_write_is() {
    let stub = Stub::new();
    let gh = GhIssueForge::new(&stub.cli);
    let t = stub.target();

    gh.ensure_label(&t, "flywheel:ready").unwrap();
    gh.ensure_milestone(&t, "Launch").unwrap();
    let refused = gh.close_issue(&t, 42, CloseReason::NotPlanned).unwrap_err();

    assert!(refused.to_string().contains("not allowed"), "{refused}");
    assert!(has(
        &stub.calls(),
        &["issue close 42", "--reason not planned"]
    ));
}

#[test]
fn a_poll_follows_pages_and_reads_milestone_and_parent() {
    let stub = Stub::new();
    stub.answer(1, Some("W/\"abc\""), POLL_PAGE, 1000);
    stub.answer(2, None, 3, 2000);
    let gh = GhIssueForge::new(&stub.cli);

    let Poll::Changed { etag, issues, more } = gh
        .poll_issues(&stub.target(), Some("2026-01-01T00:00:00Z"), None)
        .unwrap()
    else {
        panic!("the stub answered 200")
    };

    assert_eq!(issues.len(), POLL_PAGE + 3);
    assert!(!more);
    assert_eq!(etag.as_deref(), Some("W/\"abc\""));
    assert_eq!(issues[0].milestone.as_deref(), Some("Launch"));
    assert_eq!(issues[0].parent, Parent::Issue(7));
    assert_eq!(issues[0].labels, ["flywheel:ready"]);
    let calls = stub.calls();
    assert!(has(
        &calls,
        &[
            "sort=updated&direction=asc",
            "since=2026-01-01T00:00:00Z",
            "page=1"
        ]
    ));
    assert!(has(&calls, &["page=2"]));
    assert!(!has(&calls, &["page=3"]), "a short page ends the read");
}

#[test]
fn a_poll_stops_at_the_page_limit_and_says_there_is_more() {
    let stub = Stub::new();
    for page in 1..=MAX_POLL_PAGES {
        stub.answer(page, None, POLL_PAGE, page * 1000);
    }
    let gh = GhIssueForge::new(&stub.cli);

    let Poll::Changed { issues, more, .. } = gh.poll_issues(&stub.target(), None, None).unwrap()
    else {
        panic!("the stub answered 200")
    };

    assert!(more);
    assert_eq!(issues.len(), MAX_POLL_PAGES * POLL_PAGE);
    assert!(!has(
        &stub.calls(),
        &[&format!("page={}", MAX_POLL_PAGES + 1)]
    ));
}

#[test]
fn a_poll_with_the_etag_of_an_unchanged_list_costs_one_call_and_is_not_modified() {
    let stub = Stub::new();
    let gh = GhIssueForge::new(&stub.cli);

    let answer = gh
        .poll_issues(&stub.target(), None, Some("W/\"abc\""))
        .unwrap();

    assert_eq!(answer, Poll::NotModified);
    let calls = stub.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].contains("If-None-Match: W/\"abc\""));
}

#[test]
fn a_missing_gh_is_a_named_error_and_not_a_panic() {
    let empty = tempfile::tempdir().unwrap();
    let cli = ForgeCli::with_search_path(empty.path());
    let gh = GhIssueForge::new(&cli);
    let target = MirrorTarget {
        repo: "acme/app".into(),
        workdir: Path::new(empty.path()).to_path_buf(),
    };

    assert!(gh.comment(&target, 1, "x").is_err());
}
