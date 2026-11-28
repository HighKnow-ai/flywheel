# Accept an Epic Proposal

## Purpose

Shaping hands an Epic to the developer as one decision. The developer reads the exceptions first, settles the card of one Story, and accepts. Flywheel writes one grant and makes the Stories Ready.

## Sequence

```mermaid
sequenceDiagram
  participant ui as Developer UI
  participant core as Rust core
  ui->>core: S1 epic_proposal_choose
  ui->>core: S2 epic_proposal_accept
```

The seed hands the Epic over with `epic_proposal_submit` before the test starts. The test reads the board with read-only commands, which are not steps.

1. S1: The developer opens the Epic. The view shows the verdict "Autopilot can take 2 of 3 Stories on its own" and one card for the Story whose criterion has no Check. The developer selects Ask Shaping for a Check on the card. The core keeps that choice on the Story. No other Story changes.
2. S2: The developer selects Accept. In one transaction, the core writes one grant for the Epic, moves the Epic to Ready and moves each Story to Ready, except the Story that waits for a Check. That Story stays in Shaping. The Proposal is gone, and the view shows the Epic as shaped.

## Entry points

| Step | Path | Symbol |
|---|---|---|
| S1 | `packages/desktop/src-tauri/src/commands/epic_proposal.rs` | `epic_proposal_choose` |
| S1 | `packages/core/src/domain/epic_proposal.rs` | `choose_for_story` |
| S2 | `packages/desktop/src-tauri/src/commands/epic_proposal.rs` | `epic_proposal_accept` |
| S2 | `packages/core/src/domain/epic_proposal.rs` | `accept_epic_proposal` |

## Tests

| What it proves | Test path | Covers steps |
|---|---|---|
| An Epic Proposal is settled and accepted in the real UI: two Stories Ready, the Story with no Check kept in Shaping. | `packages/desktop/e2e/flows/epic-proposal.spec.ts` | S1-S2 |
| Accept writes one grant and is the developer's act. Send back needs a note. The read model puts the exceptions first. | `packages/core/tests/epic_proposal.rs` | S1-S2 |
| The view shows the verdict, the cards, the table and the waves, and both actions. | `packages/desktop/src/shaping/__tests__/epic-proposal.test.tsx` | S1-S2 |

## Design

See `packages/core/src/domain/epic_proposal.rs` and `packages/core/src/domain/authority.rs` (`grant_epic_in_tx`).

## Last verified

`126ae0371`
