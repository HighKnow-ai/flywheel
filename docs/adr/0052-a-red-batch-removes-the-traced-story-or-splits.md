# A red Batch removes the Story it traces to, or splits

Decided on 2026-11-28 (issue #2115, part of #2111). It says what is built. Its Decision, Known deviations and Enforced by were part of ADR 0050, word for word, and were split out to keep each record to one decision; its Context, Rejected alternatives and Consequences are new text written at the split.

## Context

A Batch lands several Stories behind one Merge gate run (ADR 0051). When that run is red, landing nothing wastes the green Stories, and re-running the whole Batch repeats the failure. The gate's verdict names the failing paths, and each Story's diff is known.

## Decision

- **A red Merge gate of a Batch** (`autopilot/red_batch.rs`) is read as data when the forge has it: the gate's `gate-verdict` annotation gives a `class` and the `failing_paths`. What follows:
  - A code red whose failing paths each fall in the diff of one Story, the same Story for all, removes that Story. The request is closed, the Story gets a Correction row and goes back to Running, and the other Stories land as a new Landing. The plan then resumes the Story.
  - A red that traces to no Story, to several, or has no verdict as data, splits the Batch in half. Each half lands as its own Landing. A Batch of one Story has no half, so a red removes its Story.
  - An infrastructure red removes nothing. The gate runs again once, and a second infrastructure red holds the Batch: the Landing carries the reason, and its Stories show in Needs you as In review.
  - A Story's third Correction escalates it. It stays In review, the Needs you list shows it as Escalated with its corrections, and the plan neither starts it nor batches it.
  - A request closed and not merged returns its Stories to In review and marks the Batch `closed`. Each Story gets a Skip row, and the plan does not land it again: the Developer decides.

## Rejected alternatives

- **Hold the whole Batch on any red.** One Story's fault would block every other green Story until the Developer acts.
- **Re-run the gate until it passes.** A code red fails the same way each time and burns runner time.

## Consequences

- A Story can come back for a correction without the Developer, at most twice; the third Correction hands it to the Developer.
- Depends on the Run ledger (ADR 0047) for Correction rows and on Landing (ADR 0051).

## Known deviations

- Remove, Split, Hold and Escalate are not variants of the plan: they need the forge's verdict and each Story's diff, so `red_batch::act_on_red` takes them in the apply step, and the pure `red_batch::decide` holds the rule. (#2115)
- The re-run of an infrastructure red is counted, not matched to a run: a red that the tick reads again before the new run starts counts as the second red and holds the Batch. (#2115)
- Only GitHub gives the verdict as data and a gate re-run; a GitLab red always splits. (#2115)

## Enforced by

- `packages/core/tests/autopilot_red_batch.rs` `decide_traces_a_red_only_when_every_failing_path_is_one_storys_alone` `a_red_verdict_tracing_to_one_story_removes_it_writes_one_correction_and_lands_the_rest_in_a_new_landing` `an_untraceable_red_splits_the_batch_in_half_and_lands_each_half` `an_infrastructure_red_removes_nothing_and_holds_the_batch_after_one_rerun` `a_storys_third_correction_escalates_it_and_its_fourth_start_never_happens` `a_closed_request_returns_its_stories_to_review_and_is_not_landed_again`
