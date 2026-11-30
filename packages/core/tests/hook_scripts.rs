//! The hook Story points at scripts, so onboarding writes them without taking over the repository's
//! hooks (issue #2119): a repository with a hook manager keeps its own `core.hooksPath`.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use common::seeded_git_project;
use flywheel_core::domain::hook_wiring::write_hook_scripts;
use flywheel_core::git_hooks::{COMMIT_MSG_MARKER, PRE_PUSH_MARKER};

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn config_hooks_path(repo: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["config", "--get", "core.hooksPath"])
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[test]
fn the_scripts_the_hook_story_names_are_written_and_the_hooks_path_is_left_alone() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (_conn, _actor, project, repo) = seeded_git_project();
    let runtime = tempfile::tempdir().unwrap();
    let worktrees = tempfile::tempdir().unwrap();
    // SAFETY: the lock above serializes every test of this binary that touches the environment.
    unsafe {
        std::env::set_var("FLYWHEEL_RUNTIME_DIR", runtime.path());
        std::env::set_var("FLYWHEEL_WORKTREE_ROOT", worktrees.path());
    }
    Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args(["config", "core.hooksPath", ".husky/_"])
        .status()
        .unwrap();

    let dir = write_hook_scripts(&project.id).unwrap();

    unsafe {
        std::env::remove_var("FLYWHEEL_RUNTIME_DIR");
        std::env::remove_var("FLYWHEEL_WORKTREE_ROOT");
    }
    assert_eq!(
        dir.file_name(),
        Some(std::ffi::OsStr::new(project.id.as_str()))
    );
    for (name, marker) in [
        ("pre-push", PRE_PUSH_MARKER),
        ("commit-msg", COMMIT_MSG_MARKER),
    ] {
        let path = dir.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(marker), "{name} carries {marker}");
        assert_ne!(path.metadata().unwrap().permissions().mode() & 0o111, 0);
    }
    assert_eq!(
        config_hooks_path(repo.path()).as_deref(),
        Some(".husky/_"),
        "the manager's own hooks path is not displaced"
    );
}
