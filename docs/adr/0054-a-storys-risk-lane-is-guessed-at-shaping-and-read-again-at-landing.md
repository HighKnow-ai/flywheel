# A Story's Risk lane is guessed at Shaping and read again at landing

Decided on 2026-11-28 (issues #2115 and #2117, part of #2111). It says what is built. Its Decision, Known deviations and Enforced by were part of ADR 0050, word for word, and were split out to keep each record to one decision; its Context, Rejected alternatives and Consequences are new text written at the split.

## Context

Autopilot must not batch a wide Story with others, or merge a one-way one (issue #2098). At Shaping only the paths a Story names are known; at landing its real diff is.

## Decision

- **Risk lanes** (issue #2098). A Story's lane is stored (`story_lanes`) with its source: Shaping's guess, or the landing check. Shaping's guess (`autopilot/shaping_lane.rs`): a Story in Shaping or Ready that has no lane, in a project with a lane command, names paths in its title, text or criteria (a word with a `/`, or a file name with a known extension). The tick asks the command for those paths (`<command> --paths <path>...`, which `hk adapter lane --paths` answers), outside the board lock, and stores the answer with source `shaping`. A command that fails leaves no guess, and is asked again for that Story only when its title, description or criteria change (`shaping_lane_asked`). The guess is written as the system actor, and never replaces a landing reading. The landing check runs the project's lane command (`projects.lane_command`, run in the repository with `<base>...<head>` after its own text, as `hk adapter lane` takes it) on the head the Story last handed off, outside the board lock, and stores the reading as Autopilot under the Epic's grant. A project with no lane command keeps the lane its Stories have, and a Story with none is contained. A project with one lands nothing of a Story until the command has read its head, and a failed read is a Skip row. A wide Story lands in a Batch of its own (`batches.solo`). A one-way Story is prepare-only: Autopilot never lands it. A Story in the forming Batch whose lane turns wide or one-way leaves it before the Batch lands.

## Rejected alternatives

- **Trusting Shaping's guess at landing.** The real diff can touch paths the Story never named.

## Consequences

- A project needs a lane command for any lane but contained; HighKnow's adapter answers one with `hk adapter lane`.

## Known deviations

- The lane command is a project column with a setter (`set_lane_command`) and no command or screen to set it. (#2115)
- A one-way Story is held by the plan, by the Batch's own admission check and by `land_singly`, not by Authority: `Act::Merge` still refuses only a prepare-only Story. (#2115)

## Enforced by

- `packages/core/tests/autopilot_lanes.rs` `plan_lands_a_wide_story_alone_and_batches_the_contained_one` `plan_never_lands_a_one_way_story` `plan_lands_a_wide_story_by_itself_in_a_project_with_no_route_for_batches` `plan_takes_a_story_that_turned_wide_or_one_way_out_of_its_forming_batch` `a_story_the_adapter_calls_wide_lands_alone_and_a_one_way_one_never_lands` `the_lane_read_is_stored_with_the_grant_that_covered_it_and_is_read_again_only_after_a_new_head` `a_story_that_turns_wide_at_landing_leaves_its_forming_batch_and_the_rest_land_without_it` `the_lane_read_runs_with_the_board_lock_free` `a_lane_that_cannot_be_read_keeps_the_story_out_of_every_landing_and_says_why_once` `a_project_with_no_lane_command_keeps_the_lane_its_story_has` `a_lane_is_stored_only_for_a_story_whose_epic_holds_a_live_grant`
- `packages/core/tests/autopilot_shape_wire.rs` `the_paths_a_text_names_are_found_and_prose_is_not` `shaping_a_story_that_names_infra_paths_stores_a_guess_the_landing_check_replaces` `a_guess_never_replaces_a_landing_reading_and_a_refused_read_leaves_no_guess` `a_refused_read_is_asked_again_only_when_the_story_text_changes` `a_project_with_no_lane_command_gets_no_guess`
