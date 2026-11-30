//! F11 — `generate_handler!` owns the command surface, and a test owns `generate_handler!`.
//!
//! Every `#[tauri::command]` under `src/commands` is an IPC entry point the webview can reach once
//! it is registered, and unreachable until it is. The roster in `src/roster.rs` is the single
//! enforcement point; this gate fails the build if a command is declared but never registered
//! (silently orphaned), or registered under a name that is no command (a stale entry that will not
//! compile, or worse, shadows a rename).
//!
//! `capabilities/default.json` also carries a roster string. It is documentation only: Tauri v2's
//! ACL gates plugin commands, not this app's own `#[tauri::command]` handlers. This gate does not
//! compare against it and never edits it; narrowing a capabilities manifest is its own decision.
//!
//! Two-sided, in the house style of `packages/core/tests/pm_vocabulary_gate.rs`: the real tree must
//! be clean, and a planted in-memory violation must be caught, so an extractor that collects
//! nothing cannot pass vacuously.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The `generate_handler!` roster (D-14), as `module::function`, sorted, one per line. Listed by
/// name rather than pinned by count so the IPC surface cannot grow or shrink silently (a stray
/// `*_set_status` writer, or a lost command, fails the build) while two PRs that each delete a
/// different command touch different lines and merge without conflict. Add or remove a line in the
/// same diff as any intended change to the roster.
const ROSTER: &[&str] = &[
    "actor::actor_list",
    "autopilot_band::autopilot_band",
    "criterion::check_remove",
    "criterion::check_set",
    "criterion::criterion_accept",
    "criterion::criterion_amend",
    "criterion::criterion_create",
    "criterion::criterion_delete",
    "criterion::criterion_list",
    "criterion::criterion_unaccept",
    "dev_environment::dev_environment_choose",
    "dev_environment::dev_environment_get",
    "epic::epic_autopilot_withdraw",
    "epic::epic_create",
    "epic::epic_list",
    "epic::epic_set_state",
    "epic::epic_update",
    "epic_proposal::epic_hand_to_autopilot",
    "epic_proposal::epic_proposal_accept",
    "epic_proposal::epic_proposal_choose",
    "epic_proposal::epic_proposal_get",
    "epic_proposal::epic_proposal_send_back",
    "epic_proposal::epic_proposal_submit",
    "epic_proposal::epic_proposals_waiting",
    "events::board_visit",
    "events::events_activity_trail",
    "events::events_since_cursor",
    "fleet::fleet_blocked_queue",
    "fleet::fleet_list",
    "fleet::fleet_waiting_rounds",
    "fleet::fleet_watch_run",
    "fleet::worktree_inventory",
    "fleet::worktree_measure",
    "fleet::worktree_reclaim",
    "git_identity::git_identifier_resolve",
    "git_truth::git_facts",
    "git_truth::git_truth_focus_story",
    "landing::project_landing_get",
    "landing::project_landing_set",
    "landing::story_landing",
    "landing::story_landing_refresh",
    "menu::menu_set_action_enabled",
    "mirror::project_mirror_get",
    "mirror::project_mirror_set",
    "needs_you::needs_you_list",
    "onboarding::onboarding_accept",
    "onboarding::onboarding_report",
    "project::project_autopilot_pause",
    "project::project_autopilot_resume",
    "project::project_hide",
    "project::project_list",
    "project::project_reconcile",
    "project::project_register",
    "project::project_relocate",
    "project::project_rename",
    "project::project_restore",
    "proposal::proposal_accept",
    "proposal::proposal_amend",
    "proposal::proposal_list_for_triage",
    "proposal::proposal_list_pending",
    "proposal::proposal_reject",
    "review::review_file_patch",
    "review::story_adr_decide",
    "review::story_checks_rerun",
    "review::story_merge",
    "review::story_review",
    "roadmap::milestone_create",
    "roadmap::milestone_list",
    "roadmap::milestone_move",
    "roadmap::milestone_progress",
    "roadmap::milestone_set_state",
    "roadmap::milestone_update",
    "roadmap::roster_rows",
    "roadmap_round::epic_confirm_done",
    "roadmap_round::milestone_confirm_done",
    "roadmap_round::roadmap_revisit",
    "roadmap_round::roadmap_round_dismiss",
    "roadmap_round::roadmap_round_read",
    "session::board_blocked_summary",
    "session::board_recovery_summary",
    "session::orphan_kill",
    "session::permission_rule_revoke",
    "session::permission_rules_list",
    "session::session_acknowledge",
    "session::session_acknowledge_many",
    "session::session_answer_permission",
    "session::session_answer_question",
    "session::session_discard",
    "session::session_get",
    "session::session_log_window",
    "session::session_pending_permissions",
    "session::session_raw_window",
    "session::session_start",
    "session::session_stop",
    "session::sessions_for_story",
    "session::sessions_pending_orphans",
    "session::story_latest_session",
    "session::story_resume",
    "session::story_session_summaries",
    "session::story_start",
    "session::story_stopped",
    "session::worktree_forget_record",
    "session::worktree_recreate",
    "session::worktree_remove",
    "session::worktree_remove_check",
    "session::worktree_summary",
    "settings::backend_capability_probe",
    "settings::launch_environment",
    "settings::settings_clear_api_key",
    "settings::settings_get",
    "settings::settings_set_credential_mode",
    "settings::settings_set_notifications_enabled",
    "settings::settings_store_api_key",
    "shaping::epic_shape",
    "shaping::epic_shaping_rounds",
    "shaping::epic_shaping_session",
    "shaping::milestone_shape",
    "shaping::milestone_shaping_continue",
    "shaping::milestone_shaping_rounds",
    "shaping::milestone_shaping_session",
    "shaping::round_accept",
    "shaping::round_accept_all",
    "shaping::round_answer",
    "shaping::shaping_continue",
    "shaping::stage_close",
    "steer::session_note_send",
    "steer::story_notes",
    "steer::story_quick_start",
    "story::story_context_packet_size",
    "story::story_create",
    "story::story_drop",
    "story::story_get",
    "story::story_list",
    "story::story_list_for_project",
    "story::story_make_ready",
    "story::story_make_ready_offer",
    "story::story_move",
    "story::story_request_changes",
    "story::story_set_state",
    "story::story_update",
    "story::story_write_by_hand",
    "story_blockers::story_blocker_add",
    "story_blockers::story_blocker_remove",
    "story_blockers::story_not_before_set",
    "story_spend::story_spend_get",
    "story_spend::story_spend_set",
    "task::task_add",
    "task::task_list",
    "task::task_move",
    "task::task_rename",
    "task::task_set_note",
    "task::task_set_state",
    "worktree_open::open_command_template",
    "worktree_open::set_open_command_template",
    "worktree_open::worktree_open",
];

/// `Err` naming every difference between `roster` and `listed`, in both directions: a command the
/// roster registers that `listed` lacks, and a `listed` name the roster no longer registers.
fn check_roster_list(roster: &BTreeSet<Command>, listed: &[&str]) -> Result<(), String> {
    let roster: BTreeSet<String> = roster.iter().map(|(m, f)| format!("{m}::{f}")).collect();
    let listed: BTreeSet<String> = listed.iter().map(|s| s.to_string()).collect();
    let unlisted: Vec<&String> = roster.difference(&listed).collect();
    let missing: Vec<&String> = listed.difference(&roster).collect();
    if unlisted.is_empty() && missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the `generate_handler!` roster and ROSTER in tests/handler_roster.rs disagree; if the change \
         is intended, edit ROSTER in the same diff.\n\
         registered but not listed in ROSTER: {unlisted:?}\n\
         listed in ROSTER but not registered: {missing:?}"
    ))
}

/// `(module, function)`, the shape of a `commands::<module>::<function>` roster entry.
type Command = (String, String);

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every `#[tauri::command]` function in one module body.
///
/// A command attribute (`#[tauri::command]` or `#[tauri::command(async)]`) names the next `fn`
/// after it, skipping blank lines, doc comments and any other attribute in between. Commented-out
/// code starts with `//`, so it is never read as an attribute or a function.
fn collect_commands(module: &str, body: &str) -> BTreeSet<Command> {
    let mut found = BTreeSet::new();
    let mut armed = false;
    for line in body.lines().map(str::trim) {
        if line.starts_with("#[tauri::command") {
            armed = true;
            continue;
        }
        if !armed || line.is_empty() || line.starts_with("//") || line.starts_with("#[") {
            continue;
        }
        let rest = line.strip_prefix("pub ").unwrap_or(line);
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        if let Some(sig) = rest.strip_prefix("fn ") {
            let name: String = sig
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            found.insert((module.to_string(), name));
        }
        armed = false;
    }
    found
}

/// The entries between `generate_handler![` and its closing `]`, comments stripped. An entry that
/// is not `commands::<module>::<function>` comes back as `("?", entry)` so it is reported rather
/// than silently skipped.
fn parse_roster(main_src: &str) -> BTreeSet<Command> {
    roster_entries(main_src)
        .into_iter()
        .map(|(_, command)| command)
        .collect()
}

/// The attribute that keeps a roster entry out of a release build (issue #786).
const DEBUG_ONLY: &str = "#[cfg(debug_assertions)]";

/// The roster entries registered only in development builds: those under [`DEBUG_ONLY`].
fn debug_only_entries(main_src: &str) -> BTreeSet<Command> {
    roster_entries(main_src)
        .into_iter()
        .filter(|(attrs, _)| attrs.iter().any(|a| a == DEBUG_ONLY))
        .map(|(_, command)| command)
        .collect()
}

/// Each roster entry with the outer attributes written before it (`generate_handler!` accepts a
/// `#[cfg(..)]` per entry). The roster ends at the `]` that closes `generate_handler![`, not at
/// an attribute's own `]`.
fn roster_entries(main_src: &str) -> Vec<(Vec<String>, Command)> {
    let start = main_src
        .find("generate_handler![")
        .expect("roster.rs has no generate_handler![")
        + "generate_handler![".len();
    let mut text = String::new();
    let mut depth = 0usize;
    'lines: for line in main_src[start..].lines() {
        let code = line.split("//").next().unwrap_or("");
        for c in code.chars() {
            match c {
                '[' => depth += 1,
                ']' if depth == 0 => break 'lines,
                ']' => depth -= 1,
                _ => {}
            }
            text.push(c);
        }
        text.push('\n');
    }
    text.split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|entry| {
            let mut attrs = Vec::new();
            let mut rest = entry;
            while rest.starts_with("#[") {
                let Some(end) = rest.find(']') else { break };
                attrs.push(rest[..=end].split_whitespace().collect::<String>());
                rest = rest[end + 1..].trim_start();
            }
            let parts: Vec<&str> = rest.split("::").collect();
            let command = match parts.as_slice() {
                ["commands", module, name] => (module.to_string(), name.to_string()),
                _ => ("?".to_string(), entry.to_string()),
            };
            (attrs, command)
        })
        .collect()
}

/// `(declared but not registered, registered but not declared)`.
fn diff(declared: &BTreeSet<Command>, roster: &BTreeSet<Command>) -> (Vec<Command>, Vec<Command>) {
    (
        declared.difference(roster).cloned().collect(),
        roster.difference(declared).cloned().collect(),
    )
}

fn commands_in(dir: &Path) -> BTreeSet<Command> {
    let mut all = BTreeSet::new();
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    for path in files {
        let module = path
            .file_stem()
            .expect("file stem")
            .to_string_lossy()
            .to_string();
        if module == "mod" {
            continue; // the module list itself declares no commands
        }
        let body = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        all.extend(collect_commands(&module, &body));
    }
    all
}

#[test]
fn every_tauri_command_is_registered_in_generate_handler() {
    let declared = commands_in(&manifest_dir().join("src/commands"));
    let main_src =
        fs::read_to_string(manifest_dir().join("src/roster.rs")).expect("read roster.rs");
    let roster = parse_roster(&main_src);

    assert!(
        ROSTER.len() > 50,
        "ROSTER lists {} commands; a list that small means it was truncated",
        ROSTER.len()
    );
    assert!(
        ROSTER.windows(2).all(|w| w[0] < w[1]),
        "ROSTER must stay sorted with no duplicates, one name per line"
    );
    if let Err(e) = check_roster_list(&roster, ROSTER) {
        panic!("{e}");
    }

    let (missing, orphaned) = diff(&declared, &roster);
    assert!(
        missing.is_empty() && orphaned.is_empty(),
        "roster.rs's `generate_handler!` list is the enforcement point for the command surface; \
         `capabilities/default.json`'s roster string is documentation and is not checked here.\n\
         declared with #[tauri::command] but missing from the roster: {missing:?}\n\
         in the roster but naming no #[tauri::command] function: {orphaned:?}"
    );
}

/// Issue #786: the Environment picker's commands, and nothing else, are registered only in
/// development builds. Their module is `#[cfg(debug_assertions)]` too, so an entry without the
/// attribute would break only the release build; this fails it in every `cargo test` instead.
#[test]
fn only_the_environment_picker_is_registered_for_development_builds_alone() {
    let main_src =
        fs::read_to_string(manifest_dir().join("src/roster.rs")).expect("read roster.rs");
    let debug_only: Vec<String> = debug_only_entries(&main_src)
        .into_iter()
        .map(|(m, f)| format!("{m}::{f}"))
        .collect();
    assert_eq!(
        debug_only,
        [
            "dev_environment::dev_environment_choose",
            "dev_environment::dev_environment_get"
        ]
    );
    let mod_src =
        fs::read_to_string(manifest_dir().join("src/commands/mod.rs")).expect("read mod.rs");
    assert!(
        mod_src.contains("#[cfg(debug_assertions)]\npub mod dev_environment;"),
        "commands/mod.rs must declare dev_environment under #[cfg(debug_assertions)]"
    );
}

#[test]
fn an_attribute_on_a_roster_entry_is_read_and_does_not_end_the_roster() {
    let src = "generate_handler![\n    commands::a::one,\n    #[cfg(debug_assertions)]\n    commands::b::two,\n    commands::c::three,\n]";
    assert_eq!(
        parse_roster(src),
        BTreeSet::from([
            ("a".to_string(), "one".to_string()),
            ("b".to_string(), "two".to_string()),
            ("c".to_string(), "three".to_string()),
        ])
    );
    assert_eq!(
        debug_only_entries(src),
        BTreeSet::from([("b".to_string(), "two".to_string())])
    );
}

#[test]
fn the_roster_gate_fires_on_a_planted_violation() {
    let body = "\
/// A documented command.
#[tauri::command]
pub fn registered_one(state: u8) {}

#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub async fn registered_two() {}

#[tauri::command]
pub fn forgotten_command() {}

// #[tauri::command]
// pub fn commented_out() {}
";
    let roster_src = "tauri::generate_handler![\n    commands::planted::registered_one,\n    commands::planted::registered_two,\n    // commands::planted::commented_roster_entry,\n]";

    let declared = collect_commands("planted", body);
    assert_eq!(
        declared.len(),
        3,
        "the extractor must see all three live commands: {declared:?}"
    );

    let (missing, orphaned) = diff(&declared, &parse_roster(roster_src));
    assert_eq!(
        missing,
        vec![("planted".to_string(), "forgotten_command".to_string())]
    );
    assert!(orphaned.is_empty(), "{orphaned:?}");

    // The other direction: a roster entry that names no command is reported exactly once.
    let stale = "generate_handler![ commands::planted::registered_one, commands::planted::ghost ]";
    let (_, orphaned) = diff(
        &collect_commands("planted", "#[tauri::command]\npub fn registered_one() {}\n"),
        &parse_roster(stale),
    );
    assert_eq!(orphaned, vec![("planted".to_string(), "ghost".to_string())]);
}

/// The headless core's `READ_ONLY` list (`src/bin/flywheel-headless.rs`) leaves reads out of a flow's
/// trace. A name in it that is no command is stale and would hide a rename, so this fails it. The
/// planted case proves the extractor reads a list at all.
fn read_only_names(bin_src: &str) -> Vec<String> {
    let marker = "const READ_ONLY: &[&str] = &[";
    let start = bin_src
        .find(marker)
        .expect("flywheel-headless.rs has no READ_ONLY list")
        + marker.len();
    let body = &bin_src[start..];
    let body = &body[..body.find("];").expect("READ_ONLY is not closed")];
    body.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

#[test]
fn the_headless_read_only_list_names_only_real_commands() {
    let roster: BTreeSet<String> = parse_roster(
        &fs::read_to_string(manifest_dir().join("src/roster.rs")).expect("read roster.rs"),
    )
    .into_iter()
    .map(|(_, name)| name)
    .collect();
    let bin = fs::read_to_string(manifest_dir().join("src/bin/flywheel-headless.rs"))
        .expect("read flywheel-headless.rs");
    let listed = read_only_names(&bin);
    assert!(listed.len() > 20, "READ_ONLY looks truncated: {listed:?}");
    let stale: Vec<&String> = listed.iter().filter(|n| !roster.contains(*n)).collect();
    assert!(stale.is_empty(), "READ_ONLY names no command: {stale:?}");
    let mut sorted = listed.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted, listed,
        "READ_ONLY must stay sorted with no duplicates"
    );
}

#[test]
fn the_read_only_extractor_reads_a_planted_list() {
    let src = "const READ_ONLY: &[&str] = &[\n    \"a_list\",\n    \"b_get\",\n];";
    assert_eq!(read_only_names(src), ["a_list", "b_get"]);
}

fn roster_of(names: &[&str]) -> BTreeSet<Command> {
    let entries: Vec<String> = names.iter().map(|n| format!("commands::{n}")).collect();
    parse_roster(&format!("generate_handler![{}]", entries.join(", ")))
}

#[test]
fn the_roster_list_fails_on_an_unlisted_command() {
    let err = check_roster_list(
        &roster_of(&["planted::a", "planted::b", "planted::extra"]),
        &["planted::a", "planted::b"],
    )
    .expect_err("an unlisted command must fail");
    assert!(
        err.contains("registered but not listed in ROSTER: [\"planted::extra\"]"),
        "{err}"
    );
}

#[test]
fn the_roster_list_fails_on_a_missing_command() {
    let err = check_roster_list(
        &roster_of(&["planted::a"]),
        &["planted::a", "planted::gone"],
    )
    .expect_err("a listed command that is no longer registered must fail");
    assert!(
        err.contains("listed in ROSTER but not registered: [\"planted::gone\"]"),
        "{err}"
    );
}

#[test]
fn the_roster_list_passes_on_an_exact_match() {
    assert!(check_roster_list(
        &roster_of(&["planted::a", "planted::b"]),
        &["planted::a", "planted::b"]
    )
    .is_ok());
}
