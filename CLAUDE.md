## Project

**Flywheel (by HighKnow)**

Flywheel is an Agentic Development Environment: a desktop application that lets one developer
supervise many AI coding agents at once, across many projects, by multiplexing git worktrees.
Work is not organised as chat sessions or as files in a `.planning/` folder — it lives as epics,
tasks and issues on a project board that the agents read from *and write to*. The agent challenges
you Socratically while you shape an epic, decomposes it into tasks, fans those tasks out into
isolated worktrees, executes them, and proposes new issues back onto the board as it learns.

It is for developers running "loop engineering" — continuously draining a backlog with agents
rather than hand-driving one terminal at a time. Cyril is the first user; the desktop application
is open source, and the collaboration/cloud layer is the commercial product.

**Core Value:** **Every unit of agent work is anchored to a structured board item with real acceptance criteria —
never a chat blob.** If everything else fails, this must hold.

The corollary is the whole product thesis: *the board is the context-reconstitution mechanism that
makes `/clear` free.* A worktree is a cheap, durable resource owned by a task and outliving many
agent sessions; an agent context is expensive, short-lived and disposable. Chat-native tools cannot
discard a context without losing the thread, so their contexts rot. A board-native ADE can discard
contexts constantly and lose nothing, because every new session reconstitutes from the issue, its
acceptance criteria, prior session summaries and the diff so far. That asymmetry is the wedge.

### Constraints

- **Architecture**: Don't knowingly foreclose scheduled automations, team collaboration, the mobile/web relay, or additional agent backends ("I don't want the code structure or architecture to limit me in any way later"). Until the MVP passes its one-week test this is a constraint on design choices only: no scaffolding or proof work is built for those futures.
- **Execution model**: Local-first. Agents run on the developer's machine using their existing local agent credentials — Credentials must never leave the desk; this is also what makes the OSS desktop app independently useful.
- **Agent backend**: Claude Code only in v1, behind an adapter interface — Ship one backend well; prove the seam without paying for a second auth/streaming/tooling integration.
- **Surface**: Desktop only in v1 — Smallest v1 that proves the loop. Mobile and web are a separate milestone.
- **Licensing**: Desktop ADE open source; cloud/relay/teams commercial — The open/paid boundary must fall on a clean module seam in the codebase, not be retrofitted later.
- **Naming**: Product is "Flywheel" by HighKnow — "Harness" collides directly with Harness.io, a large company in the identical category (developer tooling / SDLC automation).

## Technology Stack

Decided. Full rationale, alternatives considered, and sources live in `docs/research/STACK.md` — read it only when a stack decision is in question.

| Layer | Choice | Version | Rule |
|---|---|---|---|
| Desktop shell | Tauri v2 (Rust core) + bundled Node.js sidecar | Tauri 2.12.x | Rust owns sidecar supervision (spawn / health-check / restart / kill-on-exit). Sidecar owns driving agent sessions. Default-deny capabilities manifest per window. `@tauri-apps/api` and each `@tauri-apps/plugin-*` move with the `tauri` and `tauri-plugin-*` crates, to the same major.minor: `tauri build` refuses a mismatch. |
| UI | React | 18/19 per `create-tauri-app` template | Every `@tauri-apps/api` invoke/listen goes through one thin adapter module so the same tree can later target a REST/WS relay. |
| Sidecar runtime | Node.js LTS, bundled as `flywheel-node` | 22.x — pinned by `NODE_VERSION` in `packages/sidecar/scripts/stage-runtime.mjs` | `pkg` and `nexe` are **not installed** and not used. The three `externalBin` entries in `tauri.conf.json` (`flywheel-sidecar`, `flywheel-node`, `flywheel-shim`) are staged by `packages/sidecar/scripts/stage-runtime.mjs`. The Node version is constrained by Tauri and the sidecar's own code, not by an Agent SDK (see the Agent backend row: the SDK is not a dependency). |
| Agent backend | Claude Code, behind an adapter interface. `@anthropic-ai/claude-agent-sdk` was the planned vehicle and is **not a dependency** | n/a | Uses the developer's local Claude Code credentials; Claude Code only in v1. The real mechanism: `packages/sidecar/src/claude-code-adapter.ts` spawns the developer's own `claude` binary, and the sidecar has one runtime dependency: `@modelcontextprotocol/sdk` 1.32.2. Do not add the SDK: its registry licence field is `SEE LICENSE IN README.md` and those terms were not read. |
| Store of record | SQLite via `rusqlite` (`bundled` feature) | 0.41.x | One shared fleet-wide DB. WAL + `busy_timeout`. Migrations via `rusqlite_migration`. Sidecar never opens the DB — it asks the Rust core over IPC. |
| Git — worktree lifecycle | System `git` CLI driven through `packages/core/src/git.rs` and `proc::output_with_timeout` (`std::process`, a deadline-watched child) — `tokio::process` is not the mechanism | git ≥ 2.44 | create / remove / list / prune, branch topology, merges. Never `git2` for these. |
| Git — hot-path reads | `git2` (libgit2) — **not installed, in no Cargo.toml** | n/a | Review and diff reads currently go through `packages/core/src/git.rs`, which shells out to the system `git` CLI (called from `review.rs`). Path autocomplete must use `git ls-files`, not a libgit2 blob walk, until the owner decides to add the dependency. |
| Scheduling | A Tokio interval per tier (`spawn_every`) in the Rust core | `tokio` 1 | Runs only the fixed-interval git-truth ticks (`packages/desktop/src-tauri/src/scheduler.rs`). There is no trigger table and no cron-expression job: scheduled automations are out of scope for the MVP. `tokio-cron-scheduler` is **not installed**: it brought `chrono`, `chrono-tz` and `croner`, and RustSec marks the first two unmaintained (RUSTSEC-2026-0543, -0555). A cron expression is added with a crate that does not use `chrono` (`cargo deny check` refuses it). |
| Dates and times | `jiff`, UTC only, through `packages/core/src/timestamp.rs` | 0.2.x | Every stored timestamp is written by `now_rfc3339` in the exact text `chrono` wrote (`...+00:00`, a fixed fraction of 0, 3, 6 or 9 digits), because queries order on the text. `chrono` is **not installed** (RUSTSEC-2026-0543). No time-zone database is compiled in. |
| PTY | `node-pty` — **not installed**; `packages/sidecar/package.json` has one runtime dependency, `@modelcontextprotocol/sdk` | n/a | Adopt only if headless `stream-json` mode proves insufficient, and then inside the sidecar. Never terminate a PTY in Rust and relay bytes to Node. |
| UI libraries | `@tanstack/react-query` v5 · `@tanstack/react-virtual` 3.14 · `react-diff-view` 3.3 · Zustand · `lucide-react` 1.77.0 (all installed in `packages/desktop/package.json`) | | Server/DB state lives only in React Query; UI state only in Zustand. Never blur the two. Icons come only from Lucide. |
| UI — styling and components | Tailwind CSS v4 (`@tailwindcss/vite`) + HighKnow's published design system `@highknow/design` (shadcn/ui primitives on Radix, compiled; `Command` wraps `cmdk`; tokens, base styles and self-hosted fonts). Decided in [ADR 0004](docs/adr/0004-tailwind-and-shadcn-ui-for-the-desktop-ui.md) and [ADR 0021](docs/adr/0021-highknow-tokens-are-the-source-and-public-sans-is-the-face.md), both amended 2026-10-27 | `@highknow/design` pinned EXACT (`0.3.0`), from the npm registry only | The shared theme values live in the package's `theme.css`; Flywheel's own roles (`attention`, `strip`, `lamp`, the Diff Tints, the chart greys, `--duration-lamp`) live only in `globals.css`, after its imports, and never redeclare a base role. No component declares a literal colour. Button and Badge add `attention` with `createButton`/`createBadge`; every visible word is passed to the package as a prop. A missing primitive is added to the design system, not generated here. |
| UI — code editor | `@monaco-editor/react` — **not installed** | n/a | No phase may plan on reusing Monaco without an install line that actually runs; the v0.1.0 install line was never run. |
| UI — graph canvas | `@xyflow/react` — **not installed** | n/a | Same rule: nothing in the tree imports it, and no phase may plan on reusing it without an install line that actually runs. |

**Do not use:** ElectricSQL, Triplit, PGlite as primary store, raw Automerge/Yjs as the board schema, NodeGit, isomorphic-git, `git2` for worktree ops, `better-sqlite3` as the canonical DB, libSQL/Turso, egui/iced. The sync engine (PowerSync vs Zero) is deferred to the relay milestone.

## Architecture

See `ARCHITECTURE.md` at the repo root.

## End-to-end tests

- Run `npm --prefix packages/desktop run e2e` to test a UI change against the real core and sidecar. Every other UI test fakes IPC.
- The command builds `flywheel-headless`, a debug-only binary that hosts the real command handlers over a localhost WebSocket. It must never enter a release build.
- Add a command in `src-tauri/src/roster.rs` only. The headless core and the app share that list.
- A command that only reads goes in `READ_ONLY` in `src-tauri/src/bin/flywheel-headless.rs`. Other commands are steps in a flow.
- A flow is a test in `packages/desktop/e2e/flows/` and a doc in `docs/flows/`. The doc's sequence diagram is the spec. The test fails when the trace differs from it.
- To accept a new flow, run `e2e -- --update` and read the diff of the doc.
- A flow of Autopilot sets `FLYWHEEL_AUTOPILOT_TICK_MS` (`agents/autopilot-agent.ts`), so its tick runs each second, not each minute. The core ignores a value that is not a positive number.
- The agent is always the script `fake-claude.mjs`. Never use a real `claude` binary, a token or the keychain in a test.
- Playwright runs two workers, so two flows run at once. A flow shares nothing with another: its own core, scratch root, ports and agent. Never give a flow a fixed port, a fixed path or a write to `$HOME`. `run.mjs` picks the Vite port for each run, and `--update` runs one worker.
- A core that is not ready in 60 s (times `FLYWHEEL_TEST_TIME_SCALE`) fails with a timeline of its start: the core's phase lines, the harness's events and a `sample` of its stacks. Every test attaches the same report as `core-start.txt`. Read it before you change a limit.
- `stop()` and `crash()` end every process of the core before the root is removed. A root that cannot be removed stays, and the test's annotation names the process that holds it.
- CI runs the command in the `e2e` job of `.github/workflows/ci.yml`. The `build` job needs it, so a red flow blocks `main`.

## Agent skills

### Issue tracker

Issues are tracked in GitHub Issues on the HighKnow monorepo, with the label `product:flywheel`, through the `gh` CLI. The public repository `HighKnow-ai/flywheel` only receives exports and outside reports. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one root `GLOSSARY.md` and one root `docs/adr/`. See `docs/agents/domain.md`.
