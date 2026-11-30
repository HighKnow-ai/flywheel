# Unattended Shaping answers its two-way questions and waits on a one-way one

Decided on 2026-11-29 (issue #2117, part of #2111; the answer is in issue #2107). It says what is built. It amends ADR 0046 in one place and leaves the rest of it as it is.

## Context

Shaping needs the Developer at every Stage, so Autopilot gets little Ready work. Ideation decides the one-way questions and closes Stage 1. Authority (ADR 0046) gives Autopilot no act before an Epic is accepted, and a grant never covers a decision on a Proposal or Close Stage.

## Decision

- **The Developer hands an Epic over once** (`unattended_shaping::hand_over`, a Shape act, one `epic.shaping_handed_over` event). It is allowed only after Stage 1 is closed. It chooses the mode, as Pause does, and decides nothing of the Epic's content. The Epic Proposal's Accept stays the Developer's one decision on an unattended Epic.
- **After the hand-over no act is the Developer's.** The session's own filings are the agent's. Everything else is Autopilot's: its answers, its decisions on Proposals, the close of Stage 2 and the submit of the Epic Proposal.
- **Authority allows those acts in a scope only.** `ShapingScope` names one handed-over Epic in Shaping that is not proposed. Inside it Autopilot may take Shape, Decide Proposal and Close Stage. Authority reads the record each act names (a Stage, a Round, a Proposal, a Story, a Criterion or the Epic) and allows only a record of that Epic. An act that names no record, such as hand over, withdraw or Send back, is the Developer's even inside a scope. Outside it, and with no hand-over, Autopilot may not. Autopilot never closes a Stage that makes the Epic Ready: `close_stage` refuses any actor but the Developer for it. Accept closes it.
- **A session starts unattended** (`begin_session`: `sessions.mode = 'unattended'`, a `session.launched_unattended` event as Autopilot). The session policy denies it every request, as for any shaping session.
- **A two-way question is answered.** A Round question is two-way unless the session marks it `one_way`, or it is an ADR offer. When a Round is posted, Autopilot answers each two-way question with its recommendation, in one transaction, and writes one `shaping_assumptions` row for each. A Proposal the session files is accepted at once.
- **A one-way question waits.** Its Round stays open and the session's call stays held. The Stage cannot advance, so no Epic Proposal exists until the Developer answers it. The test of "one-way" is the session's, told in its packet: an answer that cannot be undone cheaply after Accept.
- **The tick advances the Epic** (`autopilot/shaping_run.rs`, `unattended_shaping::advance`). With no live session it closes Stage 2 once its Stories exist and its last session completed, starts a session for an open Stage, and submits the Epic Proposal once every Story has a criterion. A Stage gets at most `MAX_SESSIONS_PER_STAGE` sessions. A Send back needs a new session.
- **The Epic Proposal lists the assumptions** (`EpicProposalView.assumptions`), before the Story table, for the Developer to read before Accept.
- **This amends ADR 0046 in one place.** Its list of what a grant never covers still holds for a grant. The hand-over is not a grant. It covers Shape, Decide Proposal and Close Stage in the scope of one handed-over Epic in Shaping that is not proposed, and a Story's blockers. It never covers the Close Stage that makes the Epic Ready, Make Ready, Accept, Confirm exit test, Drop, withdrawing an acceptance, a Gated action, or any act on another Epic.
- **The Developer withdraws a hand-over** (`withdraw_hand_over`, a Shape act, one `epic.shaping_hand_over_withdrawn` event). The next tick starts no session for the Epic. A session that runs finishes, and its later calls wait for the Developer. Autopilot cannot withdraw.

## Rejected alternatives

- **The session marks nothing and Autopilot judges by words.** A word list cannot tell a reversible choice from an irreversible one.
- **Autopilot acts as the Developer.** The event log could then not tell it from a click (ADR 0046).
- **A grant for Shaping.** A grant is the Developer's decision on the whole Epic, and it comes with Accept.

## Consequences

- Migration `0041_shaping_assumptions.sql` adds `epics.shaping_handed_at`, `round_questions.one_way` and `shaping_assumptions`.
- The `round_post` tool takes `one_way`.

## Known deviations

None.

## Enforced by

- `packages/core/tests/unattended_shaping.rs` `an_epic_shaped_unattended_with_two_two_way_questions_ends_in_a_proposal_listing_both_as_assumptions` `a_one_way_question_stops_at_a_round_and_no_proposal_exists_until_the_developer_answers_it` `an_epic_not_handed_over_is_untouched_by_the_tick_and_refuses_autopilot` `a_withdrawn_hand_over_starts_no_session_and_only_the_developer_withdraws_it` `inside_a_scope_autopilot_acts_only_on_the_scoped_epic` `autopilot_never_closes_the_last_stage_even_inside_the_scope` `autopilot_acts_on_no_record_outside_a_scope`
- `packages/core/tests/table_classification.rs` `every_table_in_the_database_is_classified_and_every_classification_exists`
- `packages/desktop/src/shaping/__tests__/epic-proposal.test.tsx` `lists each assumption Shaping made, with its answer and reason, before the Stories`
- `packages/core/tests/epic_proposal.rs` `accept_closes_the_epics_open_stages_in_its_transaction_with_events`
