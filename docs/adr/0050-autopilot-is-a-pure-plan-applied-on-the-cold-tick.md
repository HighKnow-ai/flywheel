# Autopilot is a pure plan, applied on the cold tick like the landing tick

Decided on 2026-11-28 (issue #2115, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and says what is built.

## Context

The scheduler has three fixed-interval tiers: hot, cold and fetch. Only the cold tier's `landing_tick` writes the board, and it follows ADR 0024: it reads under the board mutex, runs the forge CLI with no connection, then applies on a side connection.

The Dispatcher, the Batcher and the correction loop have no home. Written into command handlers, they could be tested only through IPC, and their rules would spread across files.

## Decision

- **The core has one Autopilot module** (`autopilot/`). Its interface is `plan(snapshot, now, limits) → [Action]` (`autopilot/rules.rs`). It is pure: no I/O, no clock of its own.
- **The snapshot is a value.** For each project it holds the running unattended sessions, the stored rate-limit facts and the Ready Stories in execution order, and whether the Developer paused the project. Each Story says whether its Epic holds a live grant, whether it is prepare-only and what blocks it.
- **The actions built are** Start a Story; Skip a Story, with the reason; Back off a project's session cap, with the reason; Form a Batch, take a Story out of it, land a wide Story alone, and land a Story singly; and Resume a Running Story that a Correction sent back.
- **The rules are:**
  - A Story is a candidate when it is Ready, its Epic holds a live grant and nothing blocks it. A prepare-only Story is never started.
  - The session cap is fleet-wide (default 4) and counts running unattended sessions.
  - Projects are served round-robin, beginning after the project of the latest unattended session.
  - A paused project (`projects.autopilot_paused`, written by `pause_project` and `resume_project` as the Developer's `Shape` act, one event for each change) skips each of its granted Ready Stories with the reason "paused" and starts nothing. The apply step reads the switch again just before each Start, and a project paused after the plan read the board skips the Start with the same reason. Its running sessions still count against the cap and are not stopped. Withdraw (`withdraw_grant`) works the same way for one Epic.
  - A project whose facts say `allowed_warning` runs at most 2 sessions. A project whose facts say `rejected` starts nothing until the reset time. A project whose weekly limit is past 70% starts nothing. A fact whose reset time has passed counts for nothing.
- **A Batch** (`autopilot/batch.rs`; how it lands is [ADR 0051](0051-a-landing-carries-one-or-more-stories.md)):
  - A Story joins its project's forming Batch when it is In review, its Epic holds a live grant, its Checks passed in the run of record, and it is not prepare-only or in the wide or one-way lane.
  - **Risk lanes** (issue #2098). A Story's lane is stored (`story_lanes`) with its source: Shaping's guess, or the landing check. The landing check runs the project's lane command (`projects.lane_command`, run in the repository with `<base>...<head>` after its own text, as `hk adapter lane` takes it) on the head the Story last handed off, outside the board lock, and stores the reading as Autopilot under the Epic's grant. A project with no lane command keeps the lane its Stories have, and a Story with none is contained. A project with one lands nothing of a Story until the command has read its head, and a failed read is a Skip row. A wide Story lands in a Batch of its own (`batches.solo`). A one-way Story is prepare-only: Autopilot never lands it. A Story in the forming Batch whose lane turns wide or one-way leaves it before the Batch lands.
  - A Batch closes at 4 Stories, or 10 minutes after its first Story joined.
  - A project with a forge or a landing command lands a closed Batch as one Landing of N Stories, by one landing branch and one request, or by one call of the landing command. A project with neither lands one Story at a time by local merge.
  - The landing tick marks every Story of a merged request Merged. A red Merge gate writes one Run ledger row of kind Merge gate.
- **A red Merge gate** removes the Story it traces to or splits the Batch: [ADR 0052](0052-a-red-batch-removes-the-traced-story-or-splits.md).
- **A thin apply step runs each action.** A Start goes through Launch in unattended mode, where Authority checks the grant. A Skip is one Run ledger row of kind Skip, written once per Story and reason. A back-off stores nothing, because the cap is worked out again on each tick. A write returns its change notices, and the host emits them.
- **The tick runs on the cold tier's cadence, following ADR 0024,** with one pass at start-up. It holds the board mutex for the snapshot and the Skip writes. A launch runs on a side connection under the Story's work lock, with the mutex free. With no live grant the tick reads once and does nothing.
- **A Start that Launch refuses** is written as a Skip, with the refusal as its reason. A launch that fails after the plan chose it parks the Story (ADR 0048) with the error as the reason, so the plan skips it until the Developer acts.

## Rejected alternatives

- **The rules in command handlers.** They could be tested only through IPC, and spread across files.
- **A separate daemon.** It would add a second process that writes the board, with its own copy of the board mutex rules.
- **A model deciding what to start or land.** Every Autopilot decision is deterministic, and a model never decides one.

## Consequences

- This is Flywheel's first scheduled automation. The spec's §12 and the exit test change with it.
- Each rate-limit rule is a table test.
- Depends on the Authority, Launch, Run ledger, session policy and change-notice decisions (ADR 46, 47, 48 and 45).

## Known deviations

- Shaping does not write a lane yet: only the landing check does, so a project with no lane command has every Story contained. The lane command is a project column with a setter (`set_lane_command`) and no command or screen to set it. (#2115)
- A one-way Story is held by the plan, by the Batch's own admission check and by `land_singly`, not by Authority: `Act::Merge` still refuses only a prepare-only Story. (#2115)
- The headless harness runs the tick, but no flow turns Autopilot on, so no flow traces it. (#2115)

## Enforced by

- `packages/core/tests/autopilot_plan.rs` `plan_starts_ready_stories_up_to_the_cap_in_epic_order` `plan_serves_projects_round_robin_from_the_one_after_the_last_served` `plan_lets_a_warning_lower_the_cap_of_its_project_only` `plan_holds_new_starts_of_a_rejected_project_until_the_reset_time` `plan_starts_nothing_past_seventy_percent_of_the_weekly_limit` `plan_starts_no_story_of_an_epic_with_no_live_grant` `plan_skips_a_story_with_an_open_blocker_and_says_why` `plan_over_the_loaded_board_skips_a_blocked_ready_story_with_the_blocker_as_its_reason` `plan_never_starts_a_prepare_only_story` `plan_closes_a_batch_at_four_stories` `plan_tops_up_a_forming_batch_and_closes_it_when_it_reaches_four` `plan_keeps_a_batch_with_fewer_stories_open_until_ten_minutes_pass` `plan_closes_a_batch_with_fewer_stories_ten_minutes_after_its_first_joined` `plan_opens_a_batch_for_the_first_story_and_leaves_it_open` `plan_never_batches_a_wide_or_prepare_only_story_or_one_whose_checks_did_not_pass` `plan_lands_a_project_with_no_forge_and_no_command_one_story_at_a_time` `plan_over_the_loaded_board_reads_a_project_with_a_forge_as_batching`
- `packages/core/tests/autopilot_batches.rs` `a_closed_batch_lands_as_one_landing_branch_and_one_request` `a_merged_request_marks_every_story_merged_as_autopilot` `a_closed_batch_lands_as_one_command_call_with_the_stories_in_order` `a_command_landing_with_no_forge_to_ask_merges_every_story_when_it_exits` `a_red_merge_gate_writes_one_ledger_row_and_changes_no_story` `a_route_that_fails_leaves_every_story_in_review_and_says_why_once` `a_story_joins_one_batch_at_a_time` `a_project_with_no_route_lands_a_story_by_local_merge_as_autopilot` `the_tick_forms_a_batch_lands_it_and_marks_the_stories_merged_when_the_request_merges` `the_landing_branch_has_the_stories_merged_onto_the_base_in_order`
- `packages/core/tests/autopilot_lanes.rs` `plan_lands_a_wide_story_alone_and_batches_the_contained_one` `plan_never_lands_a_one_way_story` `plan_lands_a_wide_story_by_itself_in_a_project_with_no_route_for_batches` `plan_takes_a_story_that_turned_wide_or_one_way_out_of_its_forming_batch` `a_story_the_adapter_calls_wide_lands_alone_and_a_one_way_one_never_lands` `the_lane_read_is_stored_with_the_grant_that_covered_it_and_is_read_again_only_after_a_new_head` `a_story_that_turns_wide_at_landing_leaves_its_forming_batch_and_the_rest_land_without_it` `the_lane_read_runs_with_the_board_lock_free` `a_lane_that_cannot_be_read_keeps_the_story_out_of_every_landing_and_says_why_once` `a_project_with_no_lane_command_keeps_the_lane_its_story_has` `a_lane_is_stored_only_for_a_story_whose_epic_holds_a_live_grant`
- `packages/core/tests/autopilot_apply.rs` `a_start_launches_unattended_and_records_the_grant` `a_repeated_skip_writes_one_ledger_row_per_reason` `the_tick_does_nothing_with_no_live_grant` `the_tick_starts_a_granted_ready_story_and_skips_a_prepare_only_one_once` `a_failing_launch_parks_the_story_once_and_the_next_tick_leaves_it_alone`
- `packages/core/tests/autopilot_pause.rs` `a_paused_project_starts_nothing_and_leaves_its_running_session_alone` `after_withdraw_the_next_tick_starts_nothing_of_the_epic_and_its_session_runs_on` `pause_and_resume_are_the_developers_acts_and_each_writes_one_event` `withdraw_is_refused_for_every_actor_but_the_developer_and_writes_one_event` `a_pause_set_after_the_plan_read_the_board_skips_the_start`
- `packages/core/tests/autopilot_plan.rs` `plan_skips_a_paused_projects_granted_ready_stories_and_starts_the_others`
- `packages/desktop/src-tauri/src/scheduler.rs` `a_start_pass_job_runs_once_at_the_start_and_then_every_period`
- `packages/desktop/src-tauri/tests/scheduler_lock.rs` `a_board_read_completes_while_the_hot_tick_runs_git_across_several_slow_worktrees`
