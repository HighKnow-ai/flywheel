//! The port the Issue mirror writes through: issues on a forge, one call per write. [`GhIssueForge`]
//! is the adapter over the `gh` CLI; [`fake::FakeIssueForge`] is the adapter tests use.
//!
//! Each method is one write and costs the forge one request of its write budget, apart from
//! `add_sub_issue`, which first reads the child's id.

use std::path::{Path, PathBuf};

use crate::forge::{last_line, ForgeCli, ForgeError};

/// Where the mirror writes: the forge repository (`owner/name`) and a directory `gh` runs in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorTarget {
    pub repo: String,
    pub workdir: PathBuf,
}

/// Why Flywheel closes an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Completed,
    NotPlanned,
}

impl CloseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            CloseReason::Completed => "completed",
            CloseReason::NotPlanned => "not_planned",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "completed" => Some(CloseReason::Completed),
            "not_planned" => Some(CloseReason::NotPlanned),
            _ => None,
        }
    }
}

/// An issue as the forge holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueView {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub closed: bool,
    pub labels: Vec<String>,
    pub updated_at: String,
    /// The login of whoever opened the issue; empty when the forge names no one.
    pub author: String,
}

/// The answer to a read of the issues changed since a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// The answer to the `etag` sent: nothing changed, and the read cost the forge nothing.
    NotModified,
    Changed {
        etag: Option<String>,
        /// Oldest change first, one page at most.
        issues: Vec<IssueView>,
    },
}

/// The issues one read returns at most.
pub const POLL_PAGE: usize = 100;

pub trait IssueForge {
    /// The number of the newest issue whose body holds `marker`, if there is one.
    fn find_by_marker(
        &self,
        target: &MirrorTarget,
        marker: &str,
    ) -> Result<Option<u64>, ForgeError>;
    /// Issues (pull requests excluded) changed since `since`, oldest change first.
    fn poll_issues(
        &self,
        target: &MirrorTarget,
        since: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Poll, ForgeError>;
    fn reopen_issue(&self, target: &MirrorTarget, number: u64) -> Result<(), ForgeError>;
    fn comment(&self, target: &MirrorTarget, number: u64, body: &str) -> Result<(), ForgeError>;
    fn ensure_label(&self, target: &MirrorTarget, label: &str) -> Result<(), ForgeError>;
    /// Create an issue with one label and return its number.
    fn create_issue(
        &self,
        target: &MirrorTarget,
        title: &str,
        body: &str,
        label: &str,
    ) -> Result<u64, ForgeError>;
    /// Set title and body, and swap `remove_label` for `add_label`.
    fn edit_issue(
        &self,
        target: &MirrorTarget,
        number: u64,
        title: &str,
        body: &str,
        add_label: &str,
        remove_label: &str,
    ) -> Result<(), ForgeError>;
    fn close_issue(
        &self,
        target: &MirrorTarget,
        number: u64,
        reason: CloseReason,
    ) -> Result<(), ForgeError>;
    fn add_sub_issue(
        &self,
        target: &MirrorTarget,
        parent: u64,
        child: u64,
    ) -> Result<(), ForgeError>;
}

/// `owner/name` of a GitHub remote URL: `https://github.com/o/r.git` and `git@github.com:o/r.git`
/// both give `o/r`. `None` for any other host.
pub fn github_slug(remote_url: &str) -> Option<String> {
    crate::forge::detect_forge(remote_url).filter(|f| *f == crate::forge::Forge::Github)?;
    let url = remote_url.trim();
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map(|(_, path)| path)?,
        None => url.split_once(':').map(|(_, path)| path)?,
    };
    let path = path.trim_matches('/').trim_end_matches(".git");
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty() && parts.next().is_none())
        .then(|| format!("{owner}/{name}"))
}

/// The `gh` CLI, signed in by the developer.
pub struct GhIssueForge<'a> {
    cli: &'a ForgeCli,
}

impl<'a> GhIssueForge<'a> {
    pub fn new(cli: &'a ForgeCli) -> Self {
        Self { cli }
    }

    fn run(&self, workdir: &Path, args: &[&str], what: &str) -> Result<String, ForgeError> {
        let out = self.cli.run_gh(workdir, args)?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(ForgeError::Failed(format!(
                "The GitHub CLI could not {what}: {}",
                last_line(&out.stderr)
            )))
        }
    }
}

fn issue_views(json: &str) -> Result<Vec<IssueView>, ForgeError> {
    let bad = |e: serde_json::Error| {
        ForgeError::Failed(format!(
            "The GitHub CLI answered with issues Flywheel cannot read: {e}"
        ))
    };
    let items: Vec<serde_json::Value> = serde_json::from_str(json).map_err(bad)?;
    Ok(items
        .iter()
        .filter(|i| i.get("pull_request").is_none())
        .filter_map(|i| {
            Some(IssueView {
                number: i.get("number")?.as_u64()?,
                title: i.get("title")?.as_str()?.to_string(),
                body: i
                    .get("body")
                    .and_then(|b| b.as_str())
                    .unwrap_or("")
                    .to_string(),
                closed: i.get("state")?.as_str()? == "closed",
                labels: i
                    .get("labels")
                    .and_then(|l| l.as_array())
                    .map(|l| {
                        l.iter()
                            .filter_map(|l| l.get("name")?.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                updated_at: i.get("updated_at")?.as_str()?.to_string(),
                author: i
                    .get("user")
                    .and_then(|u| u.get("login"))
                    .and_then(|l| l.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect())
}

impl IssueForge for GhIssueForge<'_> {
    fn find_by_marker(
        &self,
        target: &MirrorTarget,
        marker: &str,
    ) -> Result<Option<u64>, ForgeError> {
        let path = format!(
            "repos/{}/issues?state=all&sort=created&direction=desc&per_page={POLL_PAGE}",
            target.repo
        );
        let json = self.run(&target.workdir, &["api", &path], "list issues")?;
        Ok(issue_views(&json)?
            .into_iter()
            .find(|i| i.body.contains(marker))
            .map(|i| i.number))
    }

    fn poll_issues(
        &self,
        target: &MirrorTarget,
        since: Option<&str>,
        etag: Option<&str>,
    ) -> Result<Poll, ForgeError> {
        let mut path = format!(
            "repos/{}/issues?state=all&sort=updated&direction=asc&per_page={POLL_PAGE}",
            target.repo
        );
        if let Some(since) = since {
            path.push_str(&format!("&since={since}"));
        }
        let condition = etag.map(|e| format!("If-None-Match: {e}"));
        let mut args = vec!["api", "-i"];
        if let Some(condition) = &condition {
            args.extend(["-H", condition]);
        }
        args.push(&path);
        let out = self.cli.run_gh(&target.workdir, &args)?;
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        let (head, body) = stdout.split_once("\n\n").unwrap_or((&stdout, ""));
        if head.lines().next().is_some_and(|l| l.contains(" 304")) {
            return Ok(Poll::NotModified);
        }
        if !out.status.success() {
            return Err(ForgeError::Failed(format!(
                "The GitHub CLI could not list issues: {}",
                last_line(&out.stderr)
            )));
        }
        let etag = head.lines().find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("etag")
                .then(|| value.trim().to_string())
        });
        Ok(Poll::Changed {
            etag,
            issues: issue_views(body)?,
        })
    }

    fn reopen_issue(&self, target: &MirrorTarget, number: u64) -> Result<(), ForgeError> {
        let number = number.to_string();
        self.run(
            &target.workdir,
            &["issue", "reopen", &number, "--repo", &target.repo],
            "reopen an issue",
        )
        .map(|_| ())
    }

    fn comment(&self, target: &MirrorTarget, number: u64, body: &str) -> Result<(), ForgeError> {
        let number = number.to_string();
        self.run(
            &target.workdir,
            &[
                "issue",
                "comment",
                &number,
                "--repo",
                &target.repo,
                "--body",
                body,
            ],
            "comment on an issue",
        )
        .map(|_| ())
    }

    fn ensure_label(&self, target: &MirrorTarget, label: &str) -> Result<(), ForgeError> {
        match self.run(
            &target.workdir,
            &["label", "create", label, "--repo", &target.repo],
            "create a label",
        ) {
            Err(ForgeError::Failed(reason)) if reason.contains("already exists") => Ok(()),
            other => other.map(|_| ()),
        }
    }

    fn create_issue(
        &self,
        target: &MirrorTarget,
        title: &str,
        body: &str,
        label: &str,
    ) -> Result<u64, ForgeError> {
        let out = self.run(
            &target.workdir,
            &[
                "issue",
                "create",
                "--repo",
                &target.repo,
                "--title",
                title,
                "--body",
                body,
                "--label",
                label,
            ],
            "create an issue",
        )?;
        out.lines()
            .last()
            .and_then(|url| url.trim().rsplit('/').next())
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| {
                ForgeError::Failed("The GitHub CLI did not name the issue it created.".into())
            })
    }

    fn edit_issue(
        &self,
        target: &MirrorTarget,
        number: u64,
        title: &str,
        body: &str,
        add_label: &str,
        remove_label: &str,
    ) -> Result<(), ForgeError> {
        let number = number.to_string();
        let mut args = vec![
            "issue",
            "edit",
            &number,
            "--repo",
            &target.repo,
            "--title",
            title,
            "--body",
            body,
            "--add-label",
            add_label,
        ];
        if remove_label != add_label && !remove_label.is_empty() {
            args.extend(["--remove-label", remove_label]);
        }
        self.run(&target.workdir, &args, "edit an issue")
            .map(|_| ())
    }

    fn close_issue(
        &self,
        target: &MirrorTarget,
        number: u64,
        reason: CloseReason,
    ) -> Result<(), ForgeError> {
        let number = number.to_string();
        let reason = match reason {
            CloseReason::Completed => "completed",
            CloseReason::NotPlanned => "not planned",
        };
        self.run(
            &target.workdir,
            &[
                "issue",
                "close",
                &number,
                "--repo",
                &target.repo,
                "--reason",
                reason,
            ],
            "close an issue",
        )
        .map(|_| ())
    }

    fn add_sub_issue(
        &self,
        target: &MirrorTarget,
        parent: u64,
        child: u64,
    ) -> Result<(), ForgeError> {
        let child_path = format!("repos/{}/issues/{child}", target.repo);
        let id = self.run(
            &target.workdir,
            &["api", &child_path, "--jq", ".id"],
            "read an issue",
        )?;
        let parent_path = format!("repos/{}/issues/{parent}/sub_issues", target.repo);
        let field = format!("sub_issue_id={id}");
        self.run(
            &target.workdir,
            &["api", "-X", "POST", &parent_path, "-F", &field],
            "link a sub-issue",
        )
        .map(|_| ())
    }
}

/// An in-memory forge that records every write with its time.
pub mod fake {
    use std::cell::RefCell;
    use std::time::Instant;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Write {
        Label(String),
        Create {
            number: u64,
            title: String,
            body: String,
            label: String,
        },
        Edit {
            number: u64,
            title: String,
            body: String,
            add: String,
            remove: String,
        },
        Close {
            number: u64,
            reason: CloseReason,
        },
        SubIssue {
            parent: u64,
            child: u64,
        },
        Reopen {
            number: u64,
        },
        Comment {
            number: u64,
            body: String,
        },
    }

    #[derive(Default)]
    pub struct FakeIssueForge {
        pub writes: RefCell<Vec<(Instant, Write)>>,
        /// Calls that fail before this many have been made, counted over every write.
        pub fail_next: RefCell<u32>,
        next_number: RefCell<u64>,
        pub first_number: u64,
        /// The issues the fake holds, as the forge would show them.
        pub issues: RefCell<Vec<IssueView>>,
        /// The next create is made, but its answer is lost.
        pub lose_next_create_reply: RefCell<bool>,
        /// Every read of changed issues: the ETag sent, and whether it answered `NotModified`.
        pub polls: RefCell<Vec<(Option<String>, bool)>>,
        clock: RefCell<u64>,
    }

    impl FakeIssueForge {
        pub fn new(first_number: u64) -> Self {
            Self {
                first_number,
                ..Self::default()
            }
        }

        pub fn log(&self) -> Vec<Write> {
            self.writes
                .borrow()
                .iter()
                .map(|(_, w)| w.clone())
                .collect()
        }

        fn touch(&self) -> String {
            let mut clock = self.clock.borrow_mut();
            *clock += 1;
            format!("2026-01-01T00:{:02}:{:02}Z", *clock / 60, *clock % 60)
        }

        /// An edit made on the forge by someone else: the change is not a write of Flywheel's.
        pub fn edited_on_forge(&self, number: u64, change: impl FnOnce(&mut IssueView)) {
            let updated_at = self.touch();
            let mut issues = self.issues.borrow_mut();
            if let Some(issue) = issues.iter_mut().find(|i| i.number == number) {
                change(issue);
                issue.updated_at = updated_at;
            }
        }

        /// An issue opened on the forge by `author`, not by Flywheel. Returns its number.
        pub fn opened_by(&self, author: &str, title: &str, body: &str) -> u64 {
            let number = {
                let mut next = self.next_number.borrow_mut();
                *next += 1;
                self.first_number + *next - 1
            };
            let updated_at = self.touch();
            self.issues.borrow_mut().push(IssueView {
                number,
                title: title.into(),
                body: body.into(),
                closed: false,
                labels: Vec::new(),
                updated_at,
                author: author.into(),
            });
            number
        }

        pub fn issue(&self, number: u64) -> Option<IssueView> {
            self.issues
                .borrow()
                .iter()
                .find(|i| i.number == number)
                .cloned()
        }

        fn changed(&self, number: u64, change: impl FnOnce(&mut IssueView)) {
            self.edited_on_forge(number, change);
        }

        fn record(&self, write: Write) -> Result<(), ForgeError> {
            let mut fail = self.fail_next.borrow_mut();
            if *fail > 0 {
                *fail -= 1;
                return Err(ForgeError::Failed("the forge is down".into()));
            }
            self.writes.borrow_mut().push((Instant::now(), write));
            Ok(())
        }
    }

    impl IssueForge for FakeIssueForge {
        fn find_by_marker(
            &self,
            _: &MirrorTarget,
            marker: &str,
        ) -> Result<Option<u64>, ForgeError> {
            Ok(self
                .issues
                .borrow()
                .iter()
                .rev()
                .find(|i| i.body.contains(marker))
                .map(|i| i.number))
        }

        fn poll_issues(
            &self,
            _: &MirrorTarget,
            since: Option<&str>,
            etag: Option<&str>,
        ) -> Result<Poll, ForgeError> {
            let current = format!("W/\"{}\"", *self.clock.borrow());
            let unchanged = etag == Some(current.as_str());
            self.polls
                .borrow_mut()
                .push((etag.map(str::to_string), unchanged));
            if unchanged {
                return Ok(Poll::NotModified);
            }
            let mut issues: Vec<IssueView> = self
                .issues
                .borrow()
                .iter()
                .filter(|i| since.is_none_or(|s| i.updated_at.as_str() >= s))
                .cloned()
                .collect();
            issues.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
            issues.truncate(POLL_PAGE);
            Ok(Poll::Changed {
                etag: Some(current),
                issues,
            })
        }

        fn reopen_issue(&self, _: &MirrorTarget, number: u64) -> Result<(), ForgeError> {
            self.record(Write::Reopen { number })?;
            self.changed(number, |i| i.closed = false);
            Ok(())
        }

        fn comment(&self, _: &MirrorTarget, number: u64, body: &str) -> Result<(), ForgeError> {
            self.record(Write::Comment {
                number,
                body: body.into(),
            })
        }

        fn ensure_label(&self, _: &MirrorTarget, label: &str) -> Result<(), ForgeError> {
            self.record(Write::Label(label.into()))
        }

        fn create_issue(
            &self,
            _: &MirrorTarget,
            title: &str,
            body: &str,
            label: &str,
        ) -> Result<u64, ForgeError> {
            let number = {
                let next = self.next_number.borrow();
                self.first_number + *next
            };
            self.record(Write::Create {
                number,
                title: title.into(),
                body: body.into(),
                label: label.into(),
            })?;
            *self.next_number.borrow_mut() += 1;
            let updated_at = self.touch();
            self.issues.borrow_mut().push(IssueView {
                number,
                title: title.into(),
                body: body.into(),
                closed: false,
                labels: vec![label.into()],
                updated_at,
                author: "flywheel-bot".into(),
            });
            if self.lose_next_create_reply.replace(false) {
                return Err(ForgeError::Failed("the connection dropped".into()));
            }
            Ok(number)
        }

        fn edit_issue(
            &self,
            _: &MirrorTarget,
            number: u64,
            title: &str,
            body: &str,
            add_label: &str,
            remove_label: &str,
        ) -> Result<(), ForgeError> {
            self.record(Write::Edit {
                number,
                title: title.into(),
                body: body.into(),
                add: add_label.into(),
                remove: remove_label.into(),
            })?;
            self.changed(number, |i| {
                i.title = title.into();
                i.body = body.into();
                i.labels.retain(|l| l != remove_label);
                if !i.labels.iter().any(|l| l == add_label) {
                    i.labels.push(add_label.into());
                }
            });
            Ok(())
        }

        fn close_issue(
            &self,
            _: &MirrorTarget,
            number: u64,
            reason: CloseReason,
        ) -> Result<(), ForgeError> {
            self.record(Write::Close { number, reason })?;
            self.changed(number, |i| i.closed = true);
            Ok(())
        }

        fn add_sub_issue(
            &self,
            _: &MirrorTarget,
            parent: u64,
            child: u64,
        ) -> Result<(), ForgeError> {
            self.record(Write::SubIssue { parent, child })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::github_slug;

    #[test]
    fn it_reads_the_slug_of_a_github_remote() {
        for url in [
            "https://github.com/acme/app.git",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app",
            "https://user:tok@github.com/acme/app/",
        ] {
            assert_eq!(github_slug(url).as_deref(), Some("acme/app"), "{url}");
        }
        assert_eq!(github_slug("https://gitlab.com/acme/app"), None);
        assert_eq!(github_slug("/srv/git/app.git"), None);
    }
}
