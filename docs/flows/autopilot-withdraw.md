# Withdraw Autopilot from an Epic

## Purpose

The developer ends Autopilot's grant on one Epic. Running work finishes and nothing new starts.

## Sequence

```mermaid
sequenceDiagram
  participant ui as Developer UI
  participant core as Rust core
  ui->>core: S1 epic_autopilot_withdraw
```

The seed accepts an Epic Proposal before the test starts, so the Epic holds one live grant. The test reads the band with read-only commands, which are not steps.

1. S1: The board shows the Autopilot band and "Autopilot on" on the Epic row. The developer selects Withdraw. A dialog says what happens to running work. The developer selects Keep Autopilot on, and nothing changes. The developer selects Withdraw again, then Withdraw Autopilot. The core ends the grant of the Epic. The row and the band lose "Autopilot on". The Stories keep their states.

## Entry points

| Step | Path | Symbol |
|---|---|---|
| S1 | `packages/desktop/src-tauri/src/commands/epic.rs` | `epic_autopilot_withdraw` |
| S1 | `packages/core/src/domain/authority.rs` | `withdraw_grant` |

## Tests

| What it proves | Test path | Covers steps |
|---|---|---|
| Withdraw is confirmed in the real UI, ends the grant and leaves the Stories as they were. | `packages/desktop/e2e/flows/autopilot-withdraw.spec.ts` | S1 |
| The band reads each state from a seeded board, and a withdrawn grant leaves the band. | `packages/core/tests/autopilot_band.rs` | S1 |
| Withdraw asks first, calls its command and says the result. | `packages/desktop/src/autopilot/__tests__/epic-autopilot.test.tsx` | S1 |

## Design

See `packages/core/src/query/autopilot_band.rs` and `packages/core/src/domain/authority.rs`.

## Last verified

`764cc9134`
