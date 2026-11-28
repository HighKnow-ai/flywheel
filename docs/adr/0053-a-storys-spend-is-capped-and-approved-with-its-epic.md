# A Story's spend is capped, and the cap is approved with its Epic

Decided on 2026-11-28 (issue #2117, part of #2111). It says what is built. Its Decision, Known deviations and Enforced by were part of ADR 0050, word for word, and were split out to keep each record to one decision; its Context, Rejected alternatives and Consequences are new text written at the split.

## Context

An unattended session spends money with no one watching it. The Developer approves an Epic once, so a Story's limit is approved with it, and each session must know what is left (issue #2109).

## Decision

- **A Story's spend cap** (`domain/story_spend.rs`, issue #2117, [ADR 0047](0047-the-run-ledger-holds-every-verdict.md)). The Developer sets the line and the cap on a Story in Shaping (`story_spend_set`), and the Epic's Accept approves them as they stand. The plan does not read spend. The launch of an unattended session refuses a Story whose ledger already holds the whole cap, which the tick records as a failed launch that parks the Story once. An unattended session starts with `--max-budget-usd` set to the cap minus the ledger. A session that reports a cost past the cap books it and parks its Story with the reason.

## Rejected alternatives

- **A fleet-wide budget only.** One costly Story could spend what the others need, and no Story would say why it stopped.

## Consequences

- A Story with no cap starts with no budget flag, so setting a cap in Shaping is the Developer's act.
- Depends on the Run ledger (ADR 0047), where each session's spend is a row.

## Known deviations

- A Story's spend is checked at launch and when a session closes, not by the plan: a Story with a spent cap shows as a failed launch, not as a Skip with the cap as its reason. (#2117)

## Enforced by

- `packages/core/tests/story_spend.rs` `an_unattended_session_gets_the_cap_minus_the_ledger_as_its_budget` `a_start_with_nothing_left_is_refused_with_the_reason_and_creates_nothing` `a_session_that_reports_spend_past_the_cap_parks_the_story` `an_attended_session_past_the_cap_is_booked_and_never_parked` `the_cap_is_approved_with_the_epics_accept_and_frozen_after`
- `packages/desktop/src/board/__tests__/spend-panel.test.tsx` `sets the line and the cap the Developer typed` `shows nothing for a Story out of Shaping`
