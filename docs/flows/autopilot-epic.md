# Autopilot lands an Epic

## Purpose

The developer accepts an Epic Proposal, and Autopilot does the rest with no click. It starts the Stories, batches them and lands them. When the Merge gate of a Batch goes red on one Story, Autopilot removes that Story and lands the others.

## Sequence

```mermaid
sequenceDiagram
  participant ui as Developer UI
  participant core as Rust core
  participant agent as Scripted agent
  ui->>core: S1 epic_proposal_accept
  agent->>core: S2 handoff
  agent->>core: S3 handoff
  agent->>core: S4 handoff
  agent->>core: S5 handoff
  ui->>core: S6 epic_proposal_accept
  agent->>core: S7 handoff
  agent->>core: S8 handoff
  agent->>core: S9 handoff
  agent->>core: S10 handoff
  agent->>core: S11 handoff
```

The seed hands over two Epics with `epic_proposal_submit`. Each has four Stories with one Check and one Task. The agent is a script (`packages/desktop/e2e/agents/autopilot-agent.ts`). The forge CLI is a stub (`packages/desktop/e2e/agents/autopilot-forge-stub.ts`) that merges a request at its first read, unless the branch holds a file that the test marked as failing. The core ticks Autopilot every second (`FLYWHEEL_AUTOPILOT_TICK_MS`). Autopilot acts on the cold tick, so none of its acts is a step: only the developer's commands and the agent's board calls are.

1. S1: The developer accepts the first Epic. The core writes one grant and makes the four Stories Ready. This is the last act of the developer for this Epic.
2. S2-S5: Autopilot starts the four Stories. Each agent commits its own file and hands off. The four Stories are In review, and the Checks passed.
3. After S5: Autopilot puts the four Stories in one Batch, and the Batch closes at four Stories. It opens one pull request. The stub forge merges it at the next read. Each Story is Merged, as Autopilot.
4. S6: The developer accepts the second Epic. The test marked the file of one Story as failing before it did this.
5. S7-S10: The four Stories run as in step 2.
6. After S10: Autopilot opens one pull request for the Batch. The stub gate stays red on the file of one Story. Autopilot closes the request, and writes a Correction row for that Story. The Story goes back to Running. The three other Stories land as a new pull request, and the forge merges it.
7. S11: Autopilot starts a new session of the removed Story. The agent hands off, and the Story is In review. It waits there for a Batch.

## Entry points

| Step | Path | Symbol |
|---|---|---|
| S1, S6 | `packages/desktop/src-tauri/src/commands/epic_proposal.rs` | `epic_proposal_accept` |
| S1, S6 | `packages/core/src/domain/epic_proposal.rs` | `accept_epic_proposal` |
| S2-S5, S7-S11 | `packages/desktop/src-tauri/src/commands/task.rs` | `handle_inbound_board_tool_request` |
| After S1, S6 | `packages/core/src/autopilot/apply.rs` | `tick` |
| After S5, S10 | `packages/core/src/autopilot/red_batch.rs` | `act_on_red` |

## Tests

| What it proves | Test path | Covers steps |
|---|---|---|
| The real app lands an accepted Epic with no click, and a red Batch removes one Story and lands the rest. | `packages/desktop/e2e/flows/autopilot-epic.spec.ts` | S1-S11 |
| The same two stories across ticks, against fakes for the launch and the forge. | `packages/core/tests/autopilot_epic_exit.rs` | S1-S11 |

## Design

See ADR 0050 (`docs/adr/0050-autopilot-is-a-pure-plan-applied-on-the-cold-tick.md`), ADR 0051 and ADR 0052.

## Last verified

`not run`
