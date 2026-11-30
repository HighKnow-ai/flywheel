# Accepting an Epic grants Autopilot its Stories' acts, and one Authority module decides every act

Decided on 2026-11-28 (issue #2114, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and says what is built.

## Context

Principle 3 says the Developer decides: acceptance, merge and every Gated action are the Developer's explicit act. The core enforced this with `assert_human_actor`, called 52 times in 20 files. `is_human_transition` in `domain/story.rs` added a table of Story moves, and four `refuse_bare_*` guards in the desktop's `commands/story.rs` repeated some of the same rules. The check was an exact match on `actors.type = 'human'`.

Under Autopilot, the Developer accepts one Epic Proposal, and the Epic's Stories then start, have their criteria accepted on passing Checks, take corrections and merge, with no click per step. The old code had no place to record that delegation.

## Decision

- **One Authority module in the core decides every act** (`domain/authority.rs`). It names each act: Start, Resume, Accept criterion, Request changes, Take correction, Merge, Make Ready, Drop, Close Stage, Confirm exit test, Decide Proposal, Grant and Shape (every other act of the Developer's). `may(conn, principal, act, record)` answers Allowed, or Refused with a reason. `require` is `may` for an actor id, as an error.
- **There are two principals:** the Developer, and Autopilot acting under a grant (and, in a hand-over, under ADR 0055). An agent, the system actor and an unknown id are no principal and are refused every act.
- **A grant is written when the Developer accepts an Epic** (`grant_epic`). It covers that Epic's Stories, for five acts:
  - Start, and Resume;
  - Accept criterion, only on a passing, not stale Check in the run of record (`check::current_result`);
  - Take correction (In review back to Running);
  - Merge through the Merge gate, except for a prepare-only Story (`stories.prepare_only`).
- **A grant never covers** a Gated action, a decision on a Proposal, Close Stage, Make Ready, Confirm exit test, Drop, withdrawing an acceptance, or the merge of a prepare-only Story.
  ADR 0055 lets Autopilot take Decide Proposal and Close Stage in the scope of an Epic handed over for Shaping. That is a hand-over, not a grant.
- **Withdraw revokes the grant** (`withdraw_grant`). Work already running finishes, and nothing new starts. An Epic holds at most one live grant.
- **Autopilot is its own actor** (a system actor row, never the Developer's). Every event it writes carries `grant_id` in its payload, so each unattended act traces back to the Developer's one decision. The acts ADR 0055 allows in a hand-over carry no `grant_id`, and trace back to the hand-over event.
- **Pause is a project switch, not a grant.** The Autopilot tick reads it.
- Every `assert_human_actor` call, `is_human_transition` and the `refuse_bare_*` guards are replaced by a call to Authority. The Developer's behaviour is unchanged.

## Rejected alternatives

- **A new actor type checked at each call site.** It adds an exception to every call site and leaves the rule in many files.
- **A grant per Story.** The Developer decides once per Epic.
- **Autopilot acting as the Developer.** The event log could then not tell an unattended act from a click.

## Consequences

- Principle 3 in `PRODUCT.md` becomes: "The Developer decides once, upfront, and can withdraw it." The spec says which acts a grant covers.
- Migration `0023_grants.sql` adds the grants table, the Autopilot actor and `stories.prepare_only`.
- The exact `'human'` match moved from `domain/actor.rs` into Authority, as the rule for the Developer principal.

## Known deviations

- Accepting an Epic Proposal does not call `grant_epic` yet. The Epic Proposal screen does, when it is built.

## Enforced by

- `packages/core/tests/authority.rs` `every_act_is_allowed_or_refused_for_each_principal_as_the_table_says` `a_withdrawn_grant_refuses_the_next_start` `a_grant_never_merges_a_prepare_only_story` `every_autopilot_act_records_its_grant_in_the_event_log` `autopilot_accepts_a_criterion_only_on_a_passing_check_in_the_run_of_record`
- `packages/core/tests/authority_human_only.rs` `no_agent_reachable_module_calls_an_authority_writer`
- `packages/core/tests/table_classification.rs` `every_table_in_the_database_is_classified_and_every_classification_exists`
