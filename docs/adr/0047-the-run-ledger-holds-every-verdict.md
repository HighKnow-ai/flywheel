# The Run ledger holds every verdict, and replaces check_runs

Decided on 2026-11-28 (issue #2114, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and is amended here to say what is built. It re-expresses ADR 0012 and ADR 0015 and keeps their meaning. Only the table name changes in them: `check_runs` is now `run_ledger`.

## Context

`check_runs` held Check results keyed by Story and Check, with no run, actor or Landing id. Reviews live in their own tables. A Correction record had no home. "The run of record" was defined only as the hand-off run (ADR 0012).

Autopilot needs one place for every verdict. The Batcher needs a Batch's Merge gate result. Escalation counts a Story's corrections. The `retro` pass reads every Check result, Agent review and Correction record.

## Decision

- **One append-only table, `run_ledger`, holds every verdict.** Each row has a run id, a subject (a Story or a Landing), a kind (Check, Agent review, Merge gate, Correction or Skip), the actor, the head commit, the verdict, a reference to its evidence and the time.
- **Nothing updates or deletes a row.** Two triggers refuse it. A Check row has no foreign key to `checks`, so deleting a Check never deletes a verdict.
- **`check_runs` migrated into the ledger** (migration 0024), as rows of kind Check with the system actor. Each row keeps its id, its commit, its result, its exit code, its output tail and its times. Then the migration dropped `check_runs`.
- **The run of record is a query:** `run_ledger::run_of_record`, the latest Check row of each of a Story's Checks for the head the Story last handed off (`handed_off_head`). `check::current_result`, `CurrentResult::is_stale`, `check::branch_head` and `query::roster::roster_rows` keep their signatures and meaning. ADR 0012's staleness rule and ADR 0015's `stale_since` rule are the same queries over the ledger.
- **A `spend` row is money a Story spent** (issue #2117, decision #2109). It carries a source, the dollars and a basis: `estimate` (a session's reported cost, which is list-price arithmetic) or `measured` (an invoice-grade figure). The sum of a Story's `spend` rows is checked against its Spend cap, and migration 0033 rebuilt the table to allow the kind.
- **A Story's correction count is the number of its Correction rows** (`correction_count`). `append_correction` writes one. The third one escalates the Story: that is the Autopilot tick's job, and it is not built here.

## Rejected alternatives

- **A ledger beside `check_runs`.** A Check result would then have two homes.
- **Reusing the events table.** Events record state changes for the UI and the audit, and carry no verdict or evidence.

## Consequences

- The learning edge reads one table.
- A Check's run is never lost when its Check is removed. Nothing reads such a row, because every read joins `checks`.
- A test that needs a different result for a run appends a later row. It cannot edit one.

## Known deviations

- Nothing writes a `measured` spend row yet. A session's reported cost is booked as an `estimate`, which errs high, so a cap parks a Story earlier than an invoice would. (#2117)

## Enforced by

- `packages/core/tests/run_ledger.rs` `the_run_of_record_is_the_latest_check_rows_for_the_handed_off_head` `a_check_run_against_an_older_head_reads_stale_as_adr_0012_says` `a_migrated_check_run_reads_back_as_the_same_run_of_record` `no_statement_updates_or_deletes_a_ledger_row` `the_correction_count_counts_correction_rows`
- `packages/core/tests/roster_query.rs` `a_passed_check_counts_until_a_hand_off_moves_the_head_past_it` (ADR 0012's test), unchanged.
- `packages/core/tests/story_spend.rs` `ledger_rows_are_marked_estimate_or_measured_and_a_session_books_once` `a_line_over_its_cap_and_a_nonsense_figure_are_refused`
- `packages/core/src/db/migrations/0024_run_ledger.sql` `run_ledger_no_update` `run_ledger_no_delete`
