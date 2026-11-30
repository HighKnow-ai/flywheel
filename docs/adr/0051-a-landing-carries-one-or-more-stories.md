# A Landing carries one or more Stories, so a Batch is the general case

Decided on 2026-11-28 (issue #2115, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and says what is built. It amends ADR 0042 and leaves ADR 0009 as it is.

## Context

Landing assumed one Story everywhere: the PR title was the Story's key and title, command mode received one Story's key and branch, and the merge function mixed the guard, the refusals, the route and the Developer's "Merge with failing Check" override.

Under Autopilot, the Batcher puts several In-review Stories on one branch, opens one request and lands them behind one Merge gate run. It must ask "may this Story land?" without landing it.

## Decision

- **Readiness is its own pure check** (`domain/readiness.rs`). It returns Ready, or Refused and a reason. The Developer's Merge and the Batcher both call it.
- **A Landing has its own id and carries 1 to N Stories** (`landings`, `landing_stories`). The Developer's Merge is a Landing of one.
- **A closed Batch lands by the project's route** (`autopilot/batch.rs`, behind `LandingPort`):
  - **Request route:** builds one landing branch with the Stories merged onto the base in order, pushes it and opens one request with auto-merge. The title is "Batch: " and the Story keys. The body lists each key and title, then one `Refs #N` line for each Story with a mirrored issue, in order.
  - **Command route:** runs the project's landing command once. Each Story is an argument `key=branch@worktree`, in order, and the same list is in `FLYWHEEL_BATCH_STORIES`. With no forge to ask, the Stories are Merged when the command exits 0.
  - **Local merge** (ADR 0009) takes one Story. A project with neither a forge nor a landing command lands one Story at a time by local merge.
- **Every act of landing is Autopilot's.** Authority checks the grant, and each event carries the grant id. The Batch accepts the criteria whose Checks passed, then merges.
- **The landing tick watches the request** in three phases (ADR 0024): read the Landings, ask the forge with no connection, then apply.
  - When the request merges, every Story in it becomes Merged, even if the Epic's grant was withdrawn since the request opened: the merge already happened, and Withdraw lets work in flight finish (ADR 0046).
  - When the Merge gate is red, one Run ledger row of kind Merge gate is written for each Landing and evidence. What follows (Remove, Split, Hold, Escalate) is in ADR 0052.
  - When the request closes without merging, the Stories return to In review and the Batch is `closed` (ADR 0052).
- **A route that fails** leaves every Story In review and says why once.
- **A wide Story lands alone, in a Batch of its own. A prepare-only or one-way Story never joins a Batch.** The plan decides (ADR 0050).

## Rejected alternatives

- **A Batch as a fourth route, beside the per-Story landing.** It gives two landing models, and the same bug would have two homes.
- **A Batch as a pseudo-Story.** It has no criteria, review or worktree, and it would break every Story invariant.

## Consequences

- Command mode receives the list. A project's batch tool plugs in there (`hk adapter land --stories`).
- The Developer's landing tick skips a Landing that belongs to a Batch, so only one tick acts on it.

## Known deviations

None.

## Enforced by

- `packages/core/tests/autopilot_batches.rs` `a_closed_batch_lands_as_one_landing_branch_and_one_request` `a_batch_of_two_mirrored_stories_carries_one_refs_line_each_in_story_order` `a_project_with_no_mirror_adds_no_refs_line` `a_story_with_no_issue_adds_no_refs_line` `a_merged_request_marks_every_story_merged_as_autopilot` `a_closed_batch_lands_as_one_command_call_with_the_stories_in_order` `a_command_landing_with_no_forge_to_ask_merges_every_story_when_it_exits` `a_red_merge_gate_writes_one_ledger_row_and_changes_no_story` `a_route_that_fails_leaves_every_story_in_review_and_says_why_once` `a_story_joins_one_batch_at_a_time` `a_project_with_no_route_lands_a_story_by_local_merge_as_autopilot` `the_tick_forms_a_batch_lands_it_and_marks_the_stories_merged_when_the_request_merges` `a_request_that_merges_after_the_grant_was_withdrawn_still_marks_every_story_merged` `the_landing_branch_has_the_stories_merged_onto_the_base_in_order`
- `packages/core/tests/autopilot_red_batch.rs` `a_closed_request_returns_its_stories_to_review_and_is_not_landed_again`
- `packages/core/tests/autopilot_lanes.rs` `a_story_the_adapter_calls_wide_lands_alone_and_a_one_way_one_never_lands`
- `packages/core/tests/landing_stories_migration.rs` `every_existing_landing_becomes_a_landing_of_one_story`
- `packages/core/tests/autopilot_plan.rs` `plan_lands_a_project_with_no_forge_and_no_command_one_story_at_a_time` `plan_never_batches_a_wide_or_prepare_only_story_or_one_whose_checks_did_not_pass`
- `packages/core/tests/authority_human_only.rs` `no_agent_reachable_module_calls_an_authority_writer` `only_the_scheduler_reaches_into_the_autopilot_module`
