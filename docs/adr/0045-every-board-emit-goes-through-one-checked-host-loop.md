# Every board emit goes through one checked host loop, and core writes return their change notices

Decided on 2026-11-27 (issue #2113, part of #2111). It was drafted in the Autopilot wayfinder (issue #2095), and the owner amended it to say what is built.

## Context

Every command handler wrote through the core, then called `emit_board_changed` itself. A write and its notice were two steps that every caller had to pair.

Autopilot writes the board in the background, often. A background write that forgets to emit leaves the board on screen out of date. That breaks Principle 1, because the board on screen then disagrees with the board.

## Decision

- **Every board-changed emit goes through one checked host loop,** `commands::emit_change`. `emit_board_changed` is private to it.
- **A core write returns the change notices it caused** (the project, the entity and its id), where a background policy calls it. The task writes do so now. The Autopilot tick's apply step does so when it is built.
- **A test refuses any call to `emit_board_changed` outside the loop.** A handler cannot emit by another route.

## Rejected alternatives

- **Emitting from the core.** The core has no Tauri dependency, and must keep none (portability).
- **A database trigger and a poll.** It adds latency and a second way to learn of a change.

## Consequences

- An Autopilot write cannot go unseen.
- The handlers shrink.
- The move changes no behaviour, so today's e2e flows prove it.

## Enforced by

- `packages/desktop/src-tauri/tests/board_changed_payload.rs` `no_call_to_emit_board_changed_sits_outside_the_emit_loop`
- `packages/core/tests/change_notices.rs` `every_board_write_returns_a_notice_for_what_it_changed`
