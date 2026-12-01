//! Hook wiring (issue #2119): onboarding never edits a repository's hook manager. It creates a Story
//! whose task wires Flywheel's hooks (the `pre-push` gate and the `commit-msg` trailer) into the
//! manager the repository already uses, so the Developer reviews and merges the change.
//!
//! The Story is prepare-only: a hook runs on every push and every commit, so a change to it is one-way
//! and Autopilot never merges it (ADR 0054). One Story per project: a second call returns the first.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::acceptance_criterion::create_criterion;
use crate::domain::check::set_check;
use crate::domain::epic::create_epic;
use crate::domain::milestone::create_milestone;
use crate::domain::story::{create_story, set_story_state, StoryState};
use crate::domain::task::add_task;
use crate::git_hooks::{commit_msg_hook_script, hooks_dir_for_repo, pre_push_hook_script};

/// The repository's hook manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookManager {
    Lefthook,
    Husky,
    /// No manager: git runs the scripts of its own hooks directory.
    PlainGit,
}

impl HookManager {
    pub fn as_str(self) -> &'static str {
        match self {
            HookManager::Lefthook => "lefthook",
            HookManager::Husky => "husky",
            HookManager::PlainGit => "plain git hooks",
        }
    }
}

const LEFTHOOK_FILES: [&str; 8] = [
    "lefthook.yml",
    "lefthook.yaml",
    "lefthook.json",
    "lefthook.toml",
    ".lefthook.yml",
    ".lefthook.yaml",
    ".lefthook.json",
    ".lefthook.toml",
];

/// The manager a repository uses, and the file or directory that shows it. Lefthook comes before
/// Husky, because a repository that holds both keeps its hooks in Lefthook's file.
pub fn detect_hook_manager(repo: &Path) -> (HookManager, String) {
    if let Some(file) = LEFTHOOK_FILES.iter().find(|f| repo.join(f).is_file()) {
        return (HookManager::Lefthook, (*file).to_string());
    }
    if repo.join(".husky").is_dir() {
        return (HookManager::Husky, ".husky".to_string());
    }
    (HookManager::PlainGit, ".git/hooks".to_string())
}

/// Write Flywheel's `pre-push` and `commit-msg` scripts into the project's hooks directory
/// ([`hooks_dir_for_repo`]) and return it. This is the writer for a repository that keeps a hook
/// manager: it never sets `core.hooksPath`, so the manager's own hooks stay in force until the hook
/// Story, which the Developer merges, calls the scripts.
pub fn write_hook_scripts(project_id: &str) -> anyhow::Result<PathBuf> {
    let real_git = crate::shim::resolve_real_git()?;
    let shim_bin = crate::shim::resolve_shim_binary()?;
    let worktree_root = crate::git::worktree_root_from_env();
    let worktree_root = worktree_root.canonicalize().unwrap_or(worktree_root);
    let dir = hooks_dir_for_repo(project_id)?;
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create the hooks directory {dir:?}"))?;
    for (name, script) in [
        (
            "pre-push",
            pre_push_hook_script(&real_git, &shim_bin, &worktree_root),
        ),
        ("commit-msg", commit_msg_hook_script(&real_git)),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, script)
            .with_context(|| format!("failed to write the {name} script to {path:?}"))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed to make {path:?} executable"))?;
    }
    Ok(dir)
}

/// The title of the hook Story.
pub const HOOK_STORY_TITLE: &str = "Wire Flywheel's hooks into the repository's hook manager";

const ONBOARDING_TITLE: &str = "Onboarding";

/// The hook Story of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookStory {
    pub story_id: String,
    pub manager: HookManager,
    /// False when the Story was already there.
    pub created: bool,
}

/// What the Story's one Task asks for, by manager. `hooks_dir` is where Flywheel writes its two scripts.
pub fn hook_task_text(manager: HookManager, location: &str, hooks_dir: &str) -> String {
    let how = match manager {
        HookManager::Lefthook => format!(
            "Add a `pre-push` and a `commit-msg` command to `{location}` that run `{hooks_dir}/pre-push` and `{hooks_dir}/commit-msg` and pass the hook's arguments on."
        ),
        HookManager::Husky => format!(
            "Add `{location}/pre-push` and `{location}/commit-msg` that run `{hooks_dir}/pre-push` and `{hooks_dir}/commit-msg` and pass the hook's arguments on."
        ),
        HookManager::PlainGit => format!(
            "Add `{location}/pre-push` and `{location}/commit-msg` that run `{hooks_dir}/pre-push` and `{hooks_dir}/commit-msg` and pass the hook's arguments on."
        ),
    };
    format!("Wire Flywheel's hooks into {}. {how}", manager.as_str())
}

/// The text that names Flywheel's script `hook` for `project_id` in a manager's file, whichever way
/// the runtime directory before it is spelled.
pub fn hook_marker(project_id: &str, hook: &str) -> String {
    format!("git-hooks/{project_id}/{hook}")
}

/// A check that the manager's own file names Flywheel's scripts.
fn hook_check(manager: HookManager, location: &str, project_id: &str) -> String {
    let grep =
        |hook: &str, file: &str| format!("grep -qF '{}' {file}", hook_marker(project_id, hook));
    match manager {
        HookManager::Lefthook => format!(
            "{} && {}",
            grep("pre-push", location),
            grep("commit-msg", location)
        ),
        HookManager::Husky | HookManager::PlainGit => format!(
            "{} && {}",
            grep("pre-push", &format!("{location}/pre-push")),
            grep("commit-msg", &format!("{location}/commit-msg"))
        ),
    }
}

/// Create the hook Story for `project_id`, prepare-only, in an Epic named Onboarding, or return the
/// one that is there. The Story names the manager found at `repo`.
pub fn create_hook_story(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
    repo: &Path,
    hooks_dir: &str,
) -> anyhow::Result<HookStory> {
    let (manager, location) = detect_hook_manager(repo);
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM stories WHERE project_id = ?1 AND title = ?2 AND state != 'dropped'",
            params![project_id, HOOK_STORY_TITLE],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(story_id) = existing {
        return Ok(HookStory {
            story_id,
            manager,
            created: false,
        });
    }
    let epic_id = onboarding_epic(conn, actor_id, project_id)?;
    let story = create_story(conn, actor_id, &epic_id, HOOK_STORY_TITLE)?;
    conn.execute(
        "UPDATE stories SET prepare_only = 1 WHERE id = ?1",
        params![story.id],
    )
    .context("failed to make the hook Story prepare-only")?;
    let criterion = create_criterion(
        conn,
        actor_id,
        &story.id,
        &format!(
            "{} runs Flywheel's pre-push and commit-msg hooks.",
            manager.as_str()
        ),
    )?;
    set_check(
        conn,
        actor_id,
        &criterion.id,
        &hook_check(manager, &location, project_id),
        None,
    )?;
    add_task(
        conn,
        actor_id,
        &story.id,
        &hook_task_text(manager, &location, hooks_dir),
    )?;
    set_story_state(conn, actor_id, &story.id, StoryState::Ready)?;
    Ok(HookStory {
        story_id: story.id,
        manager,
        created: true,
    })
}

fn onboarding_epic(
    conn: &mut Connection,
    actor_id: &str,
    project_id: &str,
) -> anyhow::Result<String> {
    let epic: Option<String> = conn
        .query_row(
            "SELECT id FROM epics WHERE project_id = ?1 AND title = ?2 AND state != 'dropped'",
            params![project_id, ONBOARDING_TITLE],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = epic {
        return Ok(id);
    }
    let milestone = create_milestone(conn, project_id, actor_id, ONBOARDING_TITLE, None)?;
    Ok(create_epic(conn, actor_id, &milestone.id, ONBOARDING_TITLE)?.id)
}
