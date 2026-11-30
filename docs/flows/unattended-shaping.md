# Shape an Epic unattended

## Purpose

A developer closes Stage 1 of a one-line Epic and hands the Epic to Autopilot. Stages 2 and 3 run with nobody at the screen. The developer answers one one-way question and then reads one Epic Proposal.

## Sequence

```mermaid
sequenceDiagram
  participant ui as Developer UI
  participant core as Rust core
  participant agent as Scripted agent
  ui->>core: S1 epic_shape
  ui->>core: S2 stage_close
  ui->>core: S3 epic_hand_to_autopilot
  agent->>core: S4 round_post
  ui->>core: S5 round_accept
  agent->>core: S6 propose_story
  agent->>core: S7 propose_story
  agent->>core: S8 propose_criterion
  agent->>core: S9 propose_criterion
```

The agent is a script (`packages/desktop/e2e/agents/unattended-shaping-agent.ts`). It acts only in a session that holds the unattended instructions. The test reads the board with read-only commands, which are not steps. Autopilot closes Stage 2, starts both sessions and submits the Epic Proposal inside the core, so none of these is a step.

1. S1-S2: The developer shapes the Epic and closes Stage 1. The close starts an attended session of Stage 2, which does nothing.
2. S3: The developer hands the Epic to Autopilot. This is the last decision of the developer on the Epic.
3. S4: The next tick starts an unattended session of Stage 2. The session posts one Round with three questions. Autopilot answers the two two-way questions with the recommendation and records an assumption for each. The one-way question stays open, and the call of the agent stays held.
4. S5: The developer accepts the recommended answer to the one-way question. This is the only answer of the developer. The agent goes on.
5. S6-S7: The agent files two Stories. Each names the paths it touches and carries a size estimate. Autopilot accepts each Proposal at once and stores the size.
6. After S7, Autopilot closes Stage 2 and starts the unattended session of Stage 3.
7. S8-S9: The agent writes one criterion with a Check for each Story. Autopilot submits the Epic Proposal. The view shows that Autopilot can take both Stories, lists the two assumptions before the Story table and shows one Check, one size and one Risk lane for each Story. The project's lane command, from `.flywheel/adapter.json`, guessed each lane from the paths of the Story.

## Entry points

| Step      | Path                                                       | Symbol                        |
| --------- | ---------------------------------------------------------- | ----------------------------- |
| S1        | `packages/desktop/src-tauri/src/commands/shaping.rs`       | `epic_shape`                  |
| S2        | `packages/desktop/src-tauri/src/commands/shaping.rs`       | `stage_close`                 |
| S3        | `packages/desktop/src-tauri/src/commands/epic_proposal.rs` | `epic_hand_to_autopilot`      |
| S3        | `packages/core/src/domain/unattended_shaping.rs`           | `hand_over`                   |
| S4, S6-S9 | `packages/desktop/src-tauri/src/commands/shaping.rs`       | `handle_shaping_tool_request` |
| S5        | `packages/desktop/src-tauri/src/commands/shaping.rs`       | `round_accept`                |
| S4-S9     | `packages/core/src/autopilot/shaping_run.rs`               | `shaping_tick`                |
| S4-S9     | `packages/core/src/domain/unattended_shaping.rs`           | `advance`                     |

## Tests

| What it proves                                                                                                                                                    | Test path                                               | Covers steps |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- | ------------ |
| One idea becomes an Epic Proposal with two Stories that have Checks. The developer answers only the one-way question, and the Proposal lists the two assumptions. | `packages/desktop/e2e/flows/unattended-shaping.spec.ts` | S1-S9        |
| The same rules in the core, without the UI.                                                                                                                       | `packages/core/tests/unattended_shaping.rs`             | S3-S9        |

## Design

See `docs/adr/0055-unattended-shaping-answers-its-two-way-questions-and-waits-on-a-one-way-one.md`.

## Last verified

`051383c6a`
