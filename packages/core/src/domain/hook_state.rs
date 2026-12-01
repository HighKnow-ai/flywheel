//! What onboarding reads about a repository's hooks and folder (issue #2119): whether Flywheel's
//! hooks already run, and whether the project is a folder of a larger repository. Both are reads; no
//! git call here writes anything.

use std::path::{Path, PathBuf};

use crate::domain::hook_wiring::{detect_hook_manager, hook_marker, HookManager};
use crate::git::git_output_at;
use crate::git_hooks::hooks_dir_for_repo;

/// How Flywheel's hooks run in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookWiring {
    /// They run already; the text says how.
    Wired(String),
    /// They do not. The note says why no Story can wire them, for plain git hooks only.
    Unwired(Option<String>),
}

fn git_line(repo: &Path, args: &[&str]) -> Option<String> {
    let out = git_output_at(repo, args).ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn holds(path: &Path, project_id: &str, hook: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.contains(&hook_marker(project_id, hook)))
}

/// Read how Flywheel's hooks run in `repo`.
pub fn read_hook_wiring(project_id: &str, repo: &Path) -> HookWiring {
    let ours = hooks_dir_for_repo(project_id).ok();
    let top = git_line(repo, &["rev-parse", "--show-toplevel"])
        .map_or_else(|| repo.to_path_buf(), PathBuf::from);
    let hooks_path = git_line(repo, &["config", "--get", "core.hooksPath"]).map(|p| {
        let p = PathBuf::from(p);
        if p.is_absolute() {
            p
        } else {
            top.join(p)
        }
    });
    if let (Some(set), Some(ours)) = (&hooks_path, &ours) {
        if canonical(set) == canonical(ours) {
            return HookWiring::Wired(format!(
                "Flywheel's hooks run through core.hooksPath ({}).",
                ours.display()
            ));
        }
    }
    let (manager, location) = detect_hook_manager(repo);
    let git_hooks = git_line(repo, &["rev-parse", "--git-common-dir"])
        .map(|d| repo.join(d).join("hooks"))
        .unwrap_or_else(|| repo.join(".git/hooks"));
    let in_dir = |dir: &Path| {
        holds(&dir.join("pre-push"), project_id, "pre-push")
            && holds(&dir.join("commit-msg"), project_id, "commit-msg")
    };
    let wired = match manager {
        HookManager::Lefthook => {
            let file = repo.join(&location);
            holds(&file, project_id, "pre-push") && holds(&file, project_id, "commit-msg")
        }
        HookManager::Husky => in_dir(&repo.join(&location)),
        HookManager::PlainGit => in_dir(&git_hooks),
    };
    if wired {
        return HookWiring::Wired(format!(
            "{} already runs Flywheel's hooks ({location}).",
            manager.as_str()
        ));
    }
    if manager != HookManager::PlainGit {
        return HookWiring::Unwired(None);
    }
    let reason = if let Some(set) = &hooks_path {
        format!(
            "core.hooksPath is set to {}, so git does not read {}.",
            set.display(),
            git_hooks.display()
        )
    } else {
        let held: Vec<&str> = ["pre-push", "commit-msg"]
            .into_iter()
            .filter(|n| git_hooks.join(n).is_file())
            .collect();
        if held.is_empty() {
            format!(
                "{} is outside version control, so no Story can change it.",
                git_hooks.display()
            )
        } else {
            format!(
                "A {} hook already exists in {} and does not name Flywheel's.",
                held.join(" and a "),
                git_hooks.display()
            )
        }
    };
    HookWiring::Unwired(Some(format!(
        "Flywheel's hooks are not installed: {reason} Wire them by hand."
    )))
}

/// The note for a project whose folder is not the top level of its repository.
pub fn folder_note(repo: &Path) -> Option<String> {
    let top = PathBuf::from(git_line(repo, &["rev-parse", "--show-toplevel"])?);
    let (top, here) = (canonical(&top), canonical(repo));
    let relative = here
        .strip_prefix(&top)
        .ok()
        .filter(|r| !r.as_os_str().is_empty())?;
    Some(format!(
        "This project is the folder `{}` of the repository at `{}`. The adapter file, the hook manager and the Conventions are read from that folder.",
        relative.display(),
        top.display()
    ))
}
