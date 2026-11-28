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
  - **The Shape check** (`domain/shape_check.rs`) judges each granted, not prepare-only Ready Story that nothing else blocks. A refused Story is never started: the plan skips it with the check's reasons, one Skip row for each Story and reason set. The board read gives the check its inputs. The Context packet needs git, so the tick measures it on a connection beside the board's, before it takes the board lock, and passes it in (`ShapeFacts`).
  - **A Story's spend cap:** [ADR 0053](0053-a-storys-spend-is-capped-and-approved-with-its-epic.md). The plan does not read spend.
  - A project whose facts say `allowed_warning` runs at most 2 sessions. A project whose facts say `rejected` starts nothing until the reset time. A project whose weekly limit is past 70% starts nothing. A fact whose reset time has passed counts for nothing.
- **A Batch** (`autopilot/batch.rs`; how it lands is [ADR 0051](0051-a-landing-carries-one-or-more-stories.md); a red Merge gate is [ADR 0052](0052-a-red-batch-removes-the-traced-story-or-splits.md)):
  - A Story joins its project's forming Batch when it is In review, its Epic holds a live grant, its Checks passed in the run of record, and it is not prepare-only or in the wide or one-way lane.
  - **Risk lanes:** [ADR 0054](0054-a-storys-risk-lane-is-guessed-at-shaping-and-read-again-at-landing.md). A wide Story lands in a Batch of its own; a one-way Story is prepare-only.
  - A Batch closes at 4 Stories, or 10 minutes after its first Story joined.
  - A project with a forge or a landing command lands a closed Batch as one Landing of N Stories, by one landing branch and one request, or by one call of the landing command. A project with neither lands one Story at a time by local merge.
  - The landing tick marks every Story of a merged request Merged. A red Merge gate writes one Run ledger row of kind Merge gate.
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

- The Shape check reads no open sub-issue count: the board holds none, and the tick passes `ShapeFacts` with `open_sub_issues` 0. Only the Context packet size is measured. (#2117)

## Enforced by

- `packages/core/tests/autopilot_epic_exit.rs` `an_accepted_epic_runs_batches_and_lands_with_no_other_act_of_the_developer` `a_red_batch_removes_the_traced_story_with_a_correction_and_the_rest_land`
- `packages/desktop/e2e/flows/autopilot-epic.spec.ts`
- `packages/core/tests/autopilot_plan.rs` `plan_starts_ready_stories_up_to_the_cap_in_epic_order` `plan_serves_projects_round_robin_from_the_one_after_the_last_served` `plan_lets_a_warning_lower_the_cap_of_its_project_only` `plan_holds_new_starts_of_a_rejected_project_until_the_reset_time` `plan_starts_nothing_past_seventy_percent_of_the_weekly_limit` `plan_starts_no_story_of_an_epic_with_no_live_grant` `plan_skips_a_story_with_an_open_blocker_and_says_why` `plan_over_the_loaded_board_skips_a_blocked_ready_story_with_the_blocker_as_its_reason` `plan_never_starts_a_prepare_only_story` `plan_closes_a_batch_at_four_stories` `plan_tops_up_a_forming_batch_and_closes_it_when_it_reaches_four` `plan_keeps_a_batch_with_fewer_stories_open_until_ten_minutes_pass` `plan_closes_a_batch_with_fewer_stories_ten_minutes_after_its_first_joined` `plan_opens_a_batch_for_the_first_story_and_leaves_it_open` `plan_never_batches_a_wide_or_prepare_only_story_or_one_whose_checks_did_not_pass` `plan_lands_a_project_with_no_forge_and_no_command_one_story_at_a_time` `plan_over_the_loaded_board_reads_a_project_with_a_forge_as_batching` `plan_skips_a_paused_projects_granted_ready_stories_and_starts_the_others`
- `packages/core/tests/autopilot_batches.rs` `a_closed_batch_lands_as_one_landing_branch_and_one_request` `a_merged_request_marks_every_story_merged_as_autopilot` `a_closed_batch_lands_as_one_command_call_with_the_stories_in_order` `a_command_landing_with_no_forge_to_ask_merges_every_story_when_it_exits` `a_red_merge_gate_writes_one_ledger_row_and_changes_no_story` `a_route_that_fails_leaves_every_story_in_review_and_says_why_once` `a_story_joins_one_batch_at_a_time` `a_project_with_no_route_lands_a_story_by_local_merge_as_autopilot` `the_tick_forms_a_batch_lands_it_and_marks_the_stories_merged_when_the_request_merges` `the_landing_branch_has_the_stories_merged_onto_the_base_in_order`
- `packages/core/tests/autopilot_apply.rs` `a_start_launches_unattended_and_records_the_grant` `a_repeated_skip_writes_one_ledger_row_per_reason` `the_tick_does_nothing_with_no_live_grant` `the_tick_starts_a_granted_ready_story_and_skips_a_prepare_only_one_once` `a_failing_launch_parks_the_story_once_and_the_next_tick_leaves_it_alone`
- `packages/core/tests/autopilot_shape_wire.rs` `the_plan_starts_a_clean_ready_story_and_skips_one_the_shape_check_refuses_once` `the_snapshot_blocks_a_story_with_an_open_sub_issue_or_an_oversized_packet` `a_story_with_no_grant_is_not_judged`
- `packages/core/tests/autopilot_pause.rs` `a_paused_project_starts_nothing_and_leaves_its_running_session_alone` `after_withdraw_the_next_tick_starts_nothing_of_the_epic_and_its_session_runs_on` `pause_and_resume_are_the_developers_acts_and_each_writes_one_event` `withdraw_is_refused_for_every_actor_but_the_developer_and_writes_one_event` `a_pause_set_after_the_plan_read_the_board_skips_the_start`
- `packages/desktop/src-tauri/src/scheduler.rs` `a_start_pass_job_runs_once_at_the_start_and_then_every_period`
- `packages/desktop/src-tauri/tests/scheduler_lock.rs` `a_board_read_completes_while_the_hot_tick_runs_git_across_several_slow_worktrees`
