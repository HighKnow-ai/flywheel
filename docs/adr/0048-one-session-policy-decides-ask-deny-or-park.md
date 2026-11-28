# One session policy in the core decides ask, deny or park

Decided on 2026-11-28 (issue #2114, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and says what is built.

## Context

Whether a request waits for the Developer was decided in five places:
- the shim's deny-list (`destructive.rs`, `shim.rs`);
- `domain/permission_request.rs`;
- the sidecar's `mcp-permission-server.ts`;
- the permission handlers in the desktop's `commands/session.rs`;
- `session_ending.rs`, at session close.

The sidecar parses `rate_limit_event`, but the core kept only one bit of it: whether the request was rejected.

Under Autopilot, a session has no human to ask. A request or a Gated action parks the Story. The session cap must back off from real rate-limit facts.

## Decision

- **The core owns one session policy** (`domain/session_policy.rs`), keyed by the session's kind and mode. For each request a session reports, `decide` answers:
  - **Ask:** attended Story sessions. A permission request card, and the session is Waiting on you.
  - **Deny:** shaping sessions, which raise no requests.
  - **Park:** unattended Story sessions. The session ends, and the Story becomes Parked, with the request as its reason.
- **A standing "always allow" rule applies in both modes.** A plain tool call that a rule of the project allows (by project, tool and pattern) is allowed, before a card or a park. A Gated action and a question never match a rule, so they ask when attended and park when unattended. Only a request that would get a card when attended parks the Story when unattended.
- **The mode is stored on the session** (`sessions.mode`, `attended` or `unattended`). Launch sets it before the spawn request leaves.
- **Every place that holds a request calls `report_request`, or obeys it:**
  - `create_pending_request` refuses unless the answer is Ask;
  - the desktop handler raises the card on Ask, refuses the held request on Deny, and on Park refuses it, then interrupts the session as Autopilot;
  - `record_ending_in_tx` labels the ending of a parked session "ended without hand-off", not "stopped by you";
  - the shim keeps its deny-list as a second line of defence, and the list is the core's `destructive::classify_in`;
  - the sidecar reports a request and relays the core's answer and its reason. It decides nothing by mode.
- **Parked is stored on the Story** (`stories.parked_at`, `stories.parked_reason`), with a `story.parked` event written as Autopilot. A new session on the Story ends the parking (`story.unparked`). The Story keeps its state.
- **The rate-limit facts of each `rate_limit_event` are stored per project and limit type** (`rate_limit_facts`: status, utilization, reset time). The desktop stores them from the sidecar's `rate_limit` event. The Autopilot tick will lower the cap from them.
- **Launch has an unattended mode** (ADR draft 2). An unattended Start or Resume asks Authority for Autopilot, is refused without a live grant, and writes a `session.launched_unattended` event with the grant's id. Its session and Running move are Autopilot's, never the Developer's.
- **An unattended Story session still reports requests.** Its spawn keeps the permission-prompt tool, because that tool is how a request reaches the core to park the Story.

## Rejected alternatives

- **A mode flag in the sidecar.** The rule would then live in a second process.
- **The sidecar ending a session to park it.** The board would learn of it only after the fact.

## Consequences

- Parked becomes a Needs you kind, in the Story that builds the surfaces.
- `mcp-permission-server.ts` only reports and obeys.
- Migration `0025_session_policy.sql` adds `sessions.mode`, the Parked columns and `rate_limit_facts`.

## Known deviations

None.

## Enforced by

- `packages/core/tests/session_policy.rs` `the_policy_table_answers_each_kind_mode_and_request` `an_unattended_request_parks_its_story_with_the_request_as_the_reason` `an_attended_request_asks_and_parks_nothing` `only_the_answer_ask_raises_a_card_and_a_parked_session_ends_on_purpose` `the_places_that_hold_a_request_obey_the_policy_and_hold_no_rule_of_their_own` `an_unattended_request_a_standing_rule_allows_is_allowed_and_parks_nothing` `an_unattended_request_no_standing_rule_covers_parks_the_story` `a_destructive_request_is_never_auto_allowed_in_either_mode` `a_shaping_session_is_denied_even_where_a_standing_rule_covers_the_call` `rate_limit_facts_are_stored_per_project_and_limit_type_and_the_latest_wins`
- `packages/core/tests/launch.rs` `a_withdrawn_grant_refuses_the_next_unattended_start` `an_unattended_start_is_autopilots_and_records_its_grant`
- `packages/sidecar/test/question-answer.test.mjs` `the sidecar reports a request and obeys the core's answer: a deny carries the core's reason`
- `packages/sidecar/test/rate-limit-wire.test.mjs` `every fixture event carries the facts the core stores, under the names it reads`
- `packages/core/tests/table_classification.rs` `every_table_in_the_database_is_classified_and_every_classification_exists`
