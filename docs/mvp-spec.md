# Flywheel MVP spec

This spec is the plan of record for the Flywheel MVP. It replaces `.planning/` (archived at the git tag `planning-archive`) and the v0.2.0 roadmap. It was written from the wayfinder map [Wayfinder: rework Flywheel's plan into an MVP](https://github.com/HighKnow-ai/flywheel/issues/4), and each section cites the tickets its decisions came from. Once this file is merged, it wins over those tickets wherever they disagree. A change to a decision is a PR to this file.

The backlog that builds it lives in GitHub Issues on `HighKnow-ai/flywheel`, in GitHub Milestones named after the Milestones in [section 10](#10-milestones). Read `GLOSSARY.md` first: every term in bold below is defined there, and code identifiers follow it exactly.

## 1. Purpose and the one-week exit test

Flywheel is a project board where one Developer shapes work with AI agents and has them carry it out. v0.1.0 wasn't usable: shaping in the app was worse than in a terminal, work ended up without Acceptance criteria, and the board didn't show a clear status. A walk of one real Epic through v0.1 was abandoned during execution, after 61 permission approvals, with review and merge never reached. The agent's thinking was strong. The surfaces and the plumbing between stages failed. ([Walk one real epic through the current build and log every blocker](https://github.com/HighKnow-ai/flywheel/issues/7))

The MVP is the whole model at minimum depth: every record type exists, each with the simplest challenge flow that works. One user (Cyril) plays every role. The MVP includes [Autopilot](#13-autopilot), which runs an accepted Epic's Stories without a click per step. The owner decided on 2026-11-27 that Autopilot is built before the exit test, so one exit test covers both.

**The MVP's exit test:** Cyril runs one week of real work across his own projects from Flywheel without dropping back to a bare Claude Code terminal. ([What does the one-week exit test count, and how is it logged?](https://github.com/HighKnow-ai/flywheel/issues/9))

- **Drop-back:** any interactive `claude` session on a counted project. It is detected as a transcript under `~/.claude/projects/` with `"entrypoint": "cli"` and a `cwd` inside a counted project or one of its worktrees. Flywheel's headless sessions record `"sdk-cli"` and don't count. Editors, git commands, running tests and quick hand edits don't count either.
- **Counted projects:** declared before the attempt starts. Two or more repos, at least one of them not Flywheel.
- **Week:** 5 working days within a 14-day window.
- **Minimum work:** at least 5 Stories merged through Flywheel's review, at least one from each counted project, and at least one Epic shaped from scratch in Flywheel and taken through to a merge.
- **Autopilot's criteria**, on top of the minimum work:
  - at least 10 Stories landed through Autopilot across the counted projects. The pilots are the two pilot projects;
  - at least one red Batch that removed a Story and landed the rest;
  - Cyril's clicks limited to: accepting an Epic, Escalations, Parked Stories, one-way merges, learning-edge Proposals and the production tag (for a project that has one);
  - zero drop-backs, as above.
- **Outcomes:**
  - **Pass**: zero drop-backs, the minimum work met and Autopilot's criteria met.
  - **Fail**: at least one drop-back, with no exemptions. The reasons become issues to fix before the next attempt.
  - **Invalid**: no drop-back, but the minimum work wasn't reached for reasons outside Flywheel.

  Every attempt is a fresh 5 days. After a drop-back the attempt keeps going so the rest of the week still turns up blockers. An early abort is a fail, recorded with its reason.
- **Workaround:** a hand edit made because an agent couldn't do the job. Tallied and reported, but it doesn't fail the attempt.
- **Logging:**
  - A script in `scripts/exit-test/`, outside the app bundle, lists the `cli` transcripts for the counted projects over the attempt's dates.
  - Cyril writes one reason line per drop-back and the workaround tally in `docs/exit-test/<start-date>-attempt-<n>.md`.
  - The script also reads Flywheel's DB read-only for secondary numbers: Gated-action prompts, Proposals filed and accepted, and sessions ended by an error or refusal.

## 2. Board model

### Records

**Roadmap** → **Milestone** → **Epic** → **Story** → **Task**s, plus **Acceptance criteria** (each with an optional **Check**), **Proposals** and links to **ADRs**. There is no PRD record: the Epic spec replaces it.

- **Roadmap:** the ordered Milestones of a project. Cyril edits it directly. Agents change it only through Proposals. A new project starts empty, and Cyril writes the first Milestone. ([How do agents propose and revisit Milestones with Cyril in the MVP?](https://github.com/HighKnow-ai/flywheel/issues/28))
- **Milestone:** an outcome with an **Exit test** and no date. Every Epic sits in exactly one Milestone. A Milestone can't be dropped while it holds an open Epic. A Done Milestone is frozen, so later changes go into a new Milestone. The **Current Milestone** is the first one in Roadmap order that is neither Done nor Dropped, and reordering is how focus changes.
- **Epic:** a short spec (problem, scope, out of scope) plus an exit test. The spec lives on the board, not in the repo, because it describes work in flight. ([Do ADRs live as repo markdown or as board records?](https://github.com/HighKnow-ai/flywheel/issues/8))
- **Story:** a thin vertical slice inside one Epic. It owns one worktree and one branch, and it can never exist outside its Epic. A Story can carry a "runs after Story X" marker, which is informational and never blocks a start. ([What does shaping an Epic into Stories with an agent look and feel like?](https://github.com/HighKnow-ai/flywheel/issues/11))
- **Acceptance criterion:** a testable statement, anchored to exactly one Story, never orphaned.
- **Check:** see [4.4](#44-checks).
- **Task:** see [4.3](#43-tasks).
- **Proposal:** the only way an agent writes to the board. It does nothing until Cyril accepts it.

### States

([What states do Stories and Epics have, and how is "Needs you" ranked?](https://github.com/HighKnow-ai/flywheel/issues/20), [How do agents propose and revisit Milestones with Cyril in the MVP?](https://github.com/HighKnow-ai/flywheel/issues/28))

**Story state:** Shaping → Ready → Running → In review → Merged. From any state except Merged, a Story can be **Dropped**.

| Transition | When |
|---|---|
| Shaping → Ready | Cyril closes the Epic's criteria Stage. A Story that arrives once the Epic's shaping is closed (a New Story from execution) is made Ready by Cyril's **Make Ready**, never by reopening the Epic's shaping: it needs the Story in Shaping, its Epic Ready or In progress, and at least one criterion ([#166](https://github.com/HighKnow-ai/flywheel/issues/166)) |
| Ready → Running | Cyril starts the Story |
| Running → In review | the agent hands off (summary plus an up-to-date Task checklist). Flywheel runs the Checks, and the Story moves to In review **whatever the results are** |
| In review → Running | Cyril requests changes. A new session starts in the same worktree with the review comments |
| In review → Merged | Cyril clicks Merge and Flywheel merges. Merged means the merge commit is on the local base branch and the worktree is removed; Flywheel never pushes (ADR 0009). A conflict keeps the Story In review with a "rebase needed" item, handled as a request for changes |
| any → Dropped | Cyril ends it on purpose. The record stays readable, the worktree and branch are removed, and it counts as closed for its Epic |

Changing criteria after Shaping is done through a Proposal, and the Story keeps its state.

The table names Cyril as the actor of each move. For a Story of an Epic under a grant, Autopilot may take Ready → Running, the criterion acceptance that precedes In review → Merged, In review → Running (a correction) and In review → Merged, as [section 13](#13-autopilot) sets out. A grant covers nothing else in this section: closing a Stage, Make Ready, Drop, Confirm exit test and every decision on a Proposal stay Cyril's.

**Epic state:** Shaping → Ready → In progress → Done. Cyril closes Shaping and sets Done. Ready (no Story started) and In progress (some Story past Ready) are derived. When every Story is Merged or Dropped, a **Confirm exit test** item asks Cyril to confirm the Epic's exit test. Confirming makes the Epic Done. Declining keeps it In progress and reopens shaping. All Stories merging never closes an Epic on its own.

**Milestone state** mirrors the Epic's: Shaping → Ready → In progress → Done, plus Dropped from any state. Done only comes when Cyril confirms the exit test.

### Attention

Attention is worked out from the session and never stored as a state. It is shown in place of the state word, tinted.

- **Waiting on you:** a live session is blocked on Cyril by a Gated action, a permission request or an open shaping question. A request waits indefinitely, with no timeout and no auto-deny.
- **Stopped:** a Running Story with no live session and no hand-off. Its actions are Resume and Drop. A stop Cyril made himself still shows Stopped but stays out of Needs you.

### Needs you

The ranked list of everything waiting on Cyril in a project. The order is: live sessions held up first, then finished or dead work, then decisions about future work. Within a kind, oldest first. Nothing is reordered by hand.

1. Gated action, permission request and an agent's question, mixed and sorted by age
2. Stopped session (not stops Cyril made himself), and a Story whose worktree is missing, whose action is Recreate
3. Review, merge conflicts included
4. Confirm exit test
5. Proposals filed during execution, as one row (see [section 5](#5-proposals-from-execution)). A Proposal that changes what a Story is judged on is its own item, ranked with Review.
6. Shaping Round waiting: a Round a live session is held on, an open Round whose session died or never launched, and a pending roadmap Round

Autopilot adds four kinds, ranked in [section 13](#needs-you-kinds-and-the-board): Escalated (2), Parked (3), Epic Proposal (5) and Yours (7).

Amended by [#156](https://github.com/HighKnow-ai/flywheel/issues/156): an agent's question ranks with Gated actions and permission requests, since it holds a live session the same way, and a missing worktree is a Stopped-kind item rather than a figure of its own. **Shipped in Milestone 4** ([#156](https://github.com/HighKnow-ai/flywheel/issues/156)), judged-on items aside: one core query ranks the list, the board shows it as a column beside the roster, and the sidebar's project figure is its length. The Proposals row shipped with [#162](https://github.com/HighKnow-ai/flywheel/issues/162). Judged-on changes shipped with [#163](https://github.com/HighKnow-ai/flywheel/issues/163): an Amend criterion, or an Amend Epic spec a Story session filed, is its own item mixed with Review by age, with its before and after and Accept / Edit / Reject in the card ([ADR-0015](adr/0015-a-judged-on-change-marks-the-last-check-run-stale-by-time.md)).

## 3. Shaping

([How does mattpocock/skills structure each stage, and can Flywheel borrow it?](https://github.com/HighKnow-ai/flywheel/issues/5), [What does shaping an Epic into Stories with an agent look and feel like?](https://github.com/HighKnow-ai/flywheel/issues/11), [How do agents propose and revisit Milestones with Cyril in the MVP?](https://github.com/HighKnow-ai/flywheel/issues/28))

Flywheel has one opinionated, built-in way of working, adapted from mattpocock/skills. Every record type is shaped by one primitive, grilling: the agent asks **Rounds** of numbered questions over a decision frontier, each question with a recommended answer. Swappable skill packs are out of scope.

### Shaping an Epic

- **Stages:** challenge the spec, then slice into Stories, then write the Acceptance criteria. Each Stage takes one or more Rounds. The agent posts the next Round once every question in the current one is answered.
- **Closing a Stage:** a Stage is closable when nothing in it is open: no unanswered question and no undecided Proposal. The criteria Stage also needs every accepted Story to have at least one accepted criterion. In shaping, an accepted criterion is one whose Proposal was accepted, which creates the criterion; its `accepted_by` stays empty until Cyril accepts it at review. Closing the criteria Stage moves every Story in Shaping, and the Epic, to Ready in one step. Even then **Cyril closes the Stage himself**. The close button lists whatever is still open, and nothing advances on its own.
- **Screen:** the board is the main surface.
  - The Epic card sits at the top, with Problem, Scope and Out of scope as fields and ADR and glossary chips.
  - Story columns hang off the Epic, left to right in execution order. Each Story's criteria are stacked underneath, with their Check as a chip or "judged at review".
  - Agent-noticed constraints show on the board (for example "shares `FeedRow.tsx`, runs after").
- **Proposals in shaping** are ghost cards (dashed, tinted) where they would land, with Accept / Amend / Reject. Rejected ones shrink and show struck through. They never go through an inbox.
- **The dock** holds the Rounds:
  - the agent's one-paragraph note for the Round
  - numbered question cards, each with a grounding line (what the agent read), a **pre-filled recommended answer** with a "because" line, and Accept or Answer differently
  - "Accept all recommended" for the Round

  An answered question folds to one line.
- **Durability:** every answer and decision is written to the board as it is made. A dead shaping session (a refusal, for example) loses nothing: the next session is rebuilt from the record being shaped and picks up the open Round.
- **Permissions:** shaping sessions are read-only plus the Proposal tools, and never raise a permission request. Anything that would write becomes a Proposal.
- **Checks** are written in the criteria Stage, as part of the criterion's Proposal. Shaping never produces Tasks.
- **ADRs in shaping** are offered as a question in the Round, with the draft and its bar lines (see [section 6](#6-adrs-and-repo-knowledge)). "Yes" creates an already-accepted Proposal attached to the Epic. "No" drops it.

### Shaping a Milestone and the Roadmap

- A Milestone has **one Stage, "Exit test"**, in the same dock. The agent challenges the exit test until it is observable, has no date, and can be told apart from neighbouring Milestones.
- Either side can start a Milestone. Cyril writes a one-line outcome, or an agent proposes one as a ghost row on the Roadmap strip. Both go into shaping.
- **The roadmap Round** is the only time an agent speaks up unprompted about the Roadmap. It has three triggers:
  - an Epic confirmed Done: one short Round on its Milestone (is the exit test still reachable, is an Epic missing or one to drop?)
  - a Milestone confirmed Done: one Roadmap Round (is the next Milestone still right? reorder, amend, retire or add?)
  - the "Revisit roadmap" button

  Nothing triggers a Round during execution. **The two Done triggers shipped** ([#134](https://github.com/HighKnow-ai/flywheel/issues/134)): Confirm exit test, on an Epic card once every Story is Merged or Dropped and on a Milestone's row and header once every Epic is Done, asks first, then moves the record to Done and starts the Round, the click being the consent; Decline reopens shaping. The packet's standing instructions end on the trigger's own line. A Done confirmed while a Round is open opens no second one: it is noted on the open Round, whose band says so and whose next packet names it.
- **A Round's output** is Proposals decided inline, or a "Roadmap still holds" line on the timeline.
- **The Round's packet**, stable parts first: every Milestone in order with its state and exit test, the Epics under each with their state and exit test, the ADR index, the triggering event, and the Roadmap Proposals Cyril rejected, with their reasons. It reads no Story detail or diffs.
- **Dismissing a Round** closes it with no change, until the next trigger.
- **Amending an exit test** after work started is an ordinary Proposal. The text changes, the change goes on the timeline and nothing is reopened.

## 4. Execution

### 4.1 Permissions

([How are agent permissions gated in the MVP?](https://github.com/HighKnow-ai/flywheel/issues/15), ADR 0001)

Allow by default inside the worktree. Review is the safety boundary. The gate catches accidents, not a hostile agent.

- **Auto-allowed:**
  - everything a Story session does inside its own worktree (`acceptEdits` plus a broad Bash allow)
  - read-only git calls, including Claude Code's own startup checks, silently and kept out of the feed
  - network access (`npm install`, `curl`)
  - `rebase` on the Story's own branch, and recursive `rm` inside the worktree
- **Asked once and remembered:** any other request gets a card with **Allow once** / **Always allow `<pattern>` in this project**. The pattern is pre-filled and editable, in Claude Code's syntax (`Bash(npm test:*)`). Rules are keyed by (project, tool, pattern). There is no session scope.
- **Gated actions:** asked every time with Allow once / Deny, and never covered by a rule. The backend enforces this. The list:
  - every `git push`
  - deleting a branch or worktree other than the Story's own
  - `reset --hard` and `clean -f`
  - rebase or `filter-branch` off the Story's own branch
  - recursive `rm` outside the worktree
  - publishing: `npm publish`, `cargo publish`, `gh pr merge`, `gh release`

  Gated actions are asked, not refused. Writes outside the worktree rely on Claude Code's own working-directory boundary.
- **Mechanism:**
  - The shim's classifier becomes a deny-list: `uncategorized` is removed, `-C <dir>` and `-c k=v` are skipped before matching, and plain `git push` and the publishing commands are added.
  - Flywheel picks one permission mode per session kind. There is no mode picker.
- **Where a waiting request surfaces:** on the Story card, at the top of the sidebar with a count, as an OS notification after about 30 s unanswered while the app is unfocused, and as the card in the session feed.

### 4.2 Context packet

([What is a Story session rebuilt from, and who catches an ADR that contradicts a live one?](https://github.com/HighKnow-ai/flywheel/issues/25))

Every Story session starts fresh from a fixed, ordered packet, stable parts first so prompt caching works:

1. Standing instructions
2. The Milestone title and exit test (one line), then the Epic spec in full
3. ADRs:
   - a one-line index (path and title) of every live ADR in the project, following supersession
   - accepted-but-unmerged ADRs attached to this Epic as full text
   - `GLOSSARY.md` by path only
4. Sibling Stories: title and state only
5. The Story, with each criterion's Check command and latest result
6. The Task checklist with states, each Task's note under it
7. Review feedback and the resume note, if any, and the Story's Proposals decided since its last session started: accepted, rejected with the reason, or closed as a duplicate ([#165](https://github.com/HighKnow-ai/flywheel/issues/165))
8. Session summaries: the last 3 in full, older ones as one line ("N earlier sessions omitted")
9. The diff so far: stat and file names, no hunks. Uncommitted changes left by a stopped session are marked as such.
10. Closing instruction

**Session summaries** have two fields, *next session must know* and *decisions*. There is no hard size budget. The Story shows the packet's size, with a soft warning above about 20K tokens. The same board state always gives the same packet. Rejected Proposals' reasons are part of the Epic's packet. Compaction plays no part.

### 4.3 Tasks

([What are a Check and a Task checklist, and who keeps them current?](https://github.com/HighKnow-ai/flywheel/issues/23))

- In its first session, the Story agent reads the code and docs the Story touches, then writes the checklist as its plan, grounded in what it found. It writes no "survey" or "explore the repo" Task. Cyril can add, edit, reorder or drop Tasks at any time.
- States: *open*, *doing*, *done*, *dropped* (with a one-line reason). At most one *doing*, which is what the roster shows as "what its agent is doing now".
- The agent updates Tasks through a board tool. Every change is written immediately, so a dead session keeps its checklist. Flywheel never infers ticks from the diff or the transcript.
- **Note:** each Task has a short free-text note. The agent writes it through `task_update`'s optional `note` argument, which replaces the previous note. The standing instructions tell it to update the *doing* Task's note whenever it learns something the next session would otherwise have to find again (findings, file paths, decisions, what is left), and always when it finishes or leaves a Task. The Context packet shows each Task's note under it. The Story's checklist shows the note collapsed by default, and Cyril can edit it like any other Task field. ([Keep what a stopped session learned: a note on each Task](https://github.com/HighKnow-ai/flywheel/issues/96))
- A flat ordered list, not linked to criteria. Open Tasks at hand-off only warn at review.
- After a request for changes, the checklist is kept, and the agent adds a Task per review point before starting.

### 4.4 Checks

- **What a Check is:** a shell command run from the project's root. Exit 0 passes. The timeout defaults to 10 min, and a timeout is labelled *timed out*, not *failed*.
- **Who can edit it:** only Cyril, at any time. The Story agent can't edit or delete a Check. If it thinks one is wrong, it says so in its hand-off. A Check may name a test that doesn't exist yet.
- **The run of record:** at hand-off, Flywheel runs every Check in the worktree, one at a time, in plain shell, with network allowed and not under the deny-list. A failing Check doesn't stop the rest from running. The agent can run Checks any time for feedback, but those runs aren't recorded.
- **Results** are *not run*, *passed*, *failed* or *timed out*. Each is tied to the commit it ran against and marked *stale* if the branch moves. A result shows as the criterion's chip on the roster and the review card.
- **What a pass does:** it only pre-ticks its criterion. Cyril still accepts every criterion at review, and a criterion with no Check starts unticked ("judged at review").
- **Failing at merge:** a failing or timed-out Check needs an explicit, recorded "Merge with failing Check".
- **Re-runs:** Cyril can re-run all Checks from review. Editing a Check resets it to *not run*. An accepted criterion-changing Proposal marks the last run stale, or, when it brings a new Check command, resets it to *not run*; the run itself is kept ([#163](https://github.com/HighKnow-ai/flywheel/issues/163)).

### 4.5 Stopped sessions and Resume

([What does a dead execution session keep, and how does it resume?](https://github.com/HighKnow-ai/flywheel/issues/26), [What does Claude Code's CLI offer for resuming a session and detecting a refusal?](https://github.com/HighKnow-ai/flywheel/issues/24))

- **Never `claude --resume`.** Resume is always a fresh session from the Context packet, and the adapter's `resumeSession` stays unsupported.
- **Ending reasons** are a best-effort label on Stopped, read from the result line and exit code: refusal, usage limit, API error, crash, app quit, stopped by Cyril, ended without hand-off, or unknown. Nothing branches on the reason. A clean exit without a hand-off counts as Stopped.
- **The worktree is left exactly as it is.** No WIP commit and no reset. Wiping the work is Cyril's call, through Drop.
- **Stub summary:** Flywheel writes a stub Session summary for a dead session: the reason, the *doing* Task with its note, and the last assistant message, truncated. It takes a slot in the last 3. The *doing* Task stays *doing*, and the packet tells the agent to re-verify it, starting from its note rather than redoing what the note records.
- **Resume** is always Cyril's click, with an optional one-line note.
- **Pending requests:** a pending Gated action or permission request expires with its session.
- **Session list:** the Story lists its sessions with ID, start and end, ending reason and summary, and each dead session's feed stays readable. The Claude session ID is stored for debugging only, and the transcript is never parsed.

### 4.6 Supervision

([Walk one real epic through the current build and log every blocker](https://github.com/HighKnow-ai/flywheel/issues/7), [Which existing subsystems are kept, frozen or deleted for the MVP?](https://github.com/HighKnow-ai/flywheel/issues/12))

- The session feed is readable: agent turns render as markdown, and tool results and Proposals render as structured rows. Hook, thinking-token and rate-limit noise stay out of it.
- A healthy run must not look stalled.
- Fleet and notifications are the Keep subsystems that get feature work: every live Story session across projects is visible from one place, and the sidebar carries each project's Needs-you count.

### 4.7 Steering a running Story: a note and a Quick Story

The owner said yes on 2026-11-20 ([ADR 0044](adr/0044-a-note-to-the-agent-and-a-quick-story.md), issue #1848).

Why: a quick fix or a "why does this fail?" question has no home on the board, so it goes to a terminal `claude` in a counted project, and that is a drop-back. These two controls keep that work on the board.

- **Note to the agent.** A Story with a live session has a card with a free-text field (at most 1000 characters). A note is Cyril's own act: an agent never sends one. The core records it as **sent**. The sidecar queues it, and the agent takes it at its next turn boundary: after the tool call it is making, or when it is about to end its turn. A note never interrupts a tool call. When the sidecar has handed it over, the note is **delivered**. The card shows each note with its state in words.
- **Not delivered.** A note whose session ends before the agent takes it reads "Not delivered. The session ended before the agent took it, and the next session does not receive it." Its text stays on the card. A note is never carried to a later session, and Resume's one-line note is the way to say it again. A note is for a moment in one session.
- **Quick Story.** One text field on the board writes a Story and starts it. The first line is the title, and the whole text is the description. The Story has one default criterion, "The request in the Story description is done, or the question is answered in the hand-off", with no Check, judged at review. It lives in the Epic "Quick Stories" of the project (made on first use in the Current Milestone, or in a Milestone "Quick Stories" when none is open). It starts with Start's launch, so it has a key, a worktree, a session and a review like any other Story. When the start fails, the Story stays Ready, and the error says so.
- **Not in scope.** No chat. A note carries no reply channel: the agent answers on the board, through its Tasks, its hand-off and its Proposals.

## 5. Proposals from execution

([How do Proposals filed during execution reach Cyril, and how are they triaged?](https://github.com/HighKnow-ai/flywheel/issues/27))

- **Targets:** execution Proposals target board records only. ADRs and glossary terms go through the Story's diff instead.
- **Never a pause:** a Proposal never pauses the agent that filed it. An agent that can't go on without an answer asks a question instead (Waiting on you).
- **One row:** Needs you has one "Proposals" row ("n from m Stories"). Its Triage button opens a drawer beside the roster, grouped by the record each Proposal lands on: each Epic, then "Roadmap · after this Milestone" for new Epics. The roster only carries an "n Proposals" marker on an Epic row. **Shipped** ([#162](https://github.com/HighKnow-ai/flywheel/issues/162)): the row, the drawer and the marker count one set, a Story session's pending Proposals less the judged-on ones, and the marker opens the drawer at its Epic. Amend edits what a Proposal carries as text (a New Story's title and description, a New Epic's title and problem); a Reorder or a Retire is accepted or rejected as filed.
- **Card:** each card shows the kind (New Story, Amend criterion, Reorder, Retire Story, New Epic, Amend Epic spec), the title, a diff for amendments, the agent's *why*, an evidence line, and the filing Story and time. A New Story's card lists the criteria it carries, each with its Check or "Judged at review".
- **A New Story carries its criteria** ([#166](https://github.com/HighKnow-ai/flywheel/issues/166)): `propose new_story` needs at least one `{ statement, check? }` (at most 20), so every Story an agent proposes is anchored to Acceptance criteria from the start. Amend keeps them.
- **Judged-on changes skip the wait:** a Proposal that changes a Story's Acceptance criteria or the Epic spec is its own Needs-you item at once, with a before/after diff and Accept / Edit / Reject inline.
- **Soft cap:** 3 open Proposals per Story session. The board tool refuses a 4th and tells the agent to merge or withdraw one.
- **Duplicates** are flagged on the card. Accepting the original closes the duplicate and tells the Story that filed it. **Shipped** ([#165](https://github.com/HighKnow-ai/flywheel/issues/165)): detection is deterministic, no fuzzy or model matching: the same kind on the same target (the same Story, criterion or Epic field), or a New Story or New Epic with the same title, any case, in the same Epic or Milestone. The agent hears it at once in `propose`'s answer, and a duplicate holds no slot under the cap. Accepting any Proposal of the group rejects the others in the same transaction, as the developer, with the reason "duplicate of <title>". Rejecting or withdrawing the original frees its duplicates, the oldest taking its place. The filing Story hears every decision through its next packet (section 7 of [4.2](#42-context-packet)), never a live push. A shaping session's Proposals are never flagged.
- **What each accepted kind does:**

  | Kind | Effect |
  |---|---|
  | New Story | created in Shaping inside its Epic, at the end of its order, with its criteria and their Checks; Cyril makes it Ready with Make Ready (§2) |
  | Amend criterion | changes the criterion and marks the last Check run stale |
  | Amend Epic spec | reaches every Story packet from the next session |
  | Reorder | changes the execution order |
  | Retire | drops the Story |
  | New Epic | created in Shaping, after the Current Milestone |

  A rejection's reason is kept in the Epic's packet.

## 6. ADRs and repo knowledge

(ADR 0002, [How does an agent propose an ADR, and how is it challenged?](https://github.com/HighKnow-ai/flywheel/issues/16), [Do ADRs live as repo markdown or as board records?](https://github.com/HighKnow-ai/flywheel/issues/8))

- **Where things live:** the board is the store of record for work. The managed project's repo (`docs/adr/`, `GLOSSARY.md`) is the store of record for knowledge about the code. The board only links to it.
- **One write path:** repo knowledge reaches the repo only through a Story's worktree, review and merge. During shaping, an ADR or glossary change is an accepted Proposal attached to the Epic, and the Epic's first Story writes it verbatim. Flywheel never commits outside a worktree.
- **Story agents write ADRs without asking**, in their worktree. Review is the only gate.
- **The bar lines:** every offered ADR carries four lines, shown beside it and never written into the file:
  - why it's hard to reverse
  - why it would surprise a reader
  - which alternative lost
  - "Relates to: ADR-NNNN… / none"

  Without the first three, there is no ADR. The packet tells the agent to check the ADR index and either supersede a related ADR or not write a new one. A Story agent gives the bar lines of each ADR it adds in its hand-off; they are stored on the review (ADR 0010).
- **Supersession:** a changed merged decision is a new ADR that opens "Supersedes ADR-NNNN", and the old one gets one `Status: superseded by ADR-MMMM` line in the same merge. Wording is fixed in place. Before merge, an accepted ADR changes by amending its Proposal.
- **No limit** on ADRs per Story.
- **Unlinked ADRs:** an ADR with no board link is shown as unlinked.

## 7. The board surface

([What does "clear project status at a glance" look like on the board?](https://github.com/HighKnow-ai/flywheel/issues/10), [How do agents propose and revisit Milestones with Cyril in the MVP?](https://github.com/HighKnow-ai/flywheel/issues/28))

The project screen, top to bottom:

1. **Roadmap strip:** one slim row per Milestone with name, state and a one-line exit test. Drag to reorder, ghost rows for Proposals, and click to switch the roster. There is no separate Roadmap screen. **Shipped in Milestone 3** ([#131](https://github.com/HighKnow-ai/flywheel/issues/131)), ghost rows aside: rows reorder by drag or from the keyboard, moving one past the first open Milestone changes the Current Milestone, Done and Dropped Milestones keep their place and read quieter, clicking a row switches the Milestone header and the roster to that Milestone, and "+ Milestone" takes a one-line outcome. Only Cyril reorders the Roadmap. **Ghost rows shipped with the roadmap Round** ([#133](https://github.com/HighKnow-ai/flywheel/issues/133)): "Revisit roadmap" on the strip starts a roadmap Round, a Round with no Stage whose project-level session proposes Roadmap changes (each a ghost row under the Milestone it lands on, with Accept / Amend / Reject) or closes it with "Roadmap still holds"; Dismiss closes it with no change, rejecting what was still undecided. A held roadmap Round is Waiting on you on the lamp, the sidebar and the queue.
2. **Milestone header:** the name, the next Milestone, the exit test as prose, and a stacked bar of Story states with "Epics done / Epics · Stories merged / Stories". **Shipped in Milestone 3** ([#106](https://github.com/HighKnow-ai/flywheel/issues/106)), ahead of the rest of this section, for the Current Milestone, with each of its Epics as a row carrying its own stacked bar and "n of m Stories merged". The core counts (one query for the header, one for the Epic rows); the renderer only draws. Waiting on you and Stopped are split out of Running, so every Story sits in exactly one segment. A Dropped Story is counted in its own box but is neither a segment nor part of "Stories": it is closed for its Epic (§2) but is not progress, so dropping one never moves the bar.
3. **Needs you:** ranked as in [section 2](#needs-you). Each item shows its kind, the record, a one-line detail (the literal command for a Gated action) and its actions: Allow once / Deny, Resume, Open review, Triage, Continue shaping.
4. **Since you last looked:** a timeline of events since Cyril's last visit, collapsed by default with the event count.
5. **Roster:**
   - one row per Epic, with its state, a stacked bar of its Stories, "n of m Stories merged" and markers for Proposals or shaping
   - each Story on one line under its Epic: state mark and word (or its attention flag), what its agent is doing now (the *doing* Task, or the diff size in review), then either an action button or "criteria x/y · tasks x/y"
   - rows that need Cyril tinted

   **Shipped** ([#159](https://github.com/HighKnow-ai/flywheel/issues/159)), the Proposals marker aside ([#162](https://github.com/HighKnow-ai/flywheel/issues/162)): one core read (`roster_rows`) returns every Story row of the picked Milestone, so a row issues no read of its own. "criteria x/y" counts a criterion accepted, or whose Check passed and is not stale against the head the Story last handed off (ADR 0012); "tasks x/y" leaves Dropped Tasks out. Waiting on you, Stopped and In review rows take the yellow tint, their state word saying which. An Epic in Shaping carries its shaping marker: its open Stage and that Stage's latest Round with its answers. The Context packet size moved off the row to the Story view.

The sidebar shows each project's Needs-you count (the number of its Needs-you items) and the running sessions in every project; the fleet-wide Waiting on you count stays as it is. Creating an Epic or a Story and moving a Story between Epics are reachable from visible controls, not only from the palette or a hidden key.

**Click model** ([#104](https://github.com/HighKnow-ai/flywheel/issues/104)): a Story row, wherever it shows (the board, the sidebar's running list, Needs you), opens the Story. The live session opens only from a control labelled as the session, which every place showing a running Story offers. Nothing opens a session on its own: not Start, not Resume, not a new session event. Back and ⌘[ return to the previous place, and the sidebar marks the current project and Story. The fleet's "All agents" list is a list of sessions, so its row opens that session and its Story key opens the Story.

## 8. Review and merge

([What are a Check and a Task checklist, and who keeps them current?](https://github.com/HighKnow-ai/flywheel/issues/23), [How does an agent propose an ADR, and how is it challenged?](https://github.com/HighKnow-ai/flywheel/issues/16), [What states do Stories and Epics have, and how is "Needs you" ranked?](https://github.com/HighKnow-ai/flywheel/issues/20))

- **Order of the review:** failing or timed-out Checks first, with their output tail. Then every Acceptance criterion with its Check chip, pre-ticked when its Check passed. Cyril accepts each criterion himself, except where a grant lets Autopilot accept a criterion on a passing Check in the run of record ([section 13](#13-autopilot)). Acceptance by any other actor is refused.
- **Warnings:** open or *doing* Tasks show as "n Tasks not done". The handing-off agent's objections to a Check are shown with it.
- **Decisions section:** `docs/adr/` and `GLOSSARY.md` changes appear in their own section, with a count.
  - Each ADR card shows the bar lines and the related live ADRs inline, and offers **Keep** (the default), **Not an ADR** (the agent deletes the file) or **Wrong decision** (two fields, what is wrong and what it should be, carried by the request for changes as one review point covering code and ADR; no agent grilling inside the review).
  - A diff to an existing ADR other than its `Status:` line is flagged ("wording or supersede?").
  - An ADR number already taken on the default branch is flagged for the agent to renumber.
  - A new ADR saying "Supersedes ADR-NNNN" while the old file, at the branch's head, has no `Status: superseded by` line is flagged too.
  - **Shipped** ([#161](https://github.com/HighKnow-ai/flywheel/issues/161), [#164](https://github.com/HighKnow-ai/flywheel/issues/164)). Not an ADR and Wrong decision are stored on the review and hold Merge; neither sends the Story back by itself. Request changes carries them, and the renumber and supersession flags, after the comments as "ADR review points", so the comments may be empty when there are any. The flags never hold Merge (ADR 0016). The bar lines come from the hand-off's `adrs`, stored on the review, or else from the ADR accepted on the Epic in shaping; the related live ADRs are resolved against the base branch (ADR 0010).
- **Actions:**
  - **Request changes** sends the Story back to Running with the comments. **Shipped** ([#158](https://github.com/HighKnow-ai/flywheel/issues/158)): one command closes the review with the comments, moves the Story and starts the fresh session in its worktree, and a failed launch leaves it Stopped, with Resume. A branch that would conflict reads **Rebase needed** on the card, naming the paths, and its action is a request for changes pre-filled with them.
  - **Re-run Checks** reruns them all.
  - **Merge** merges into the base branch, removes the worktree and links new ADRs to the Story by path. A superseded ADR is marked by its `Status: superseded by` line, which the Story's agent writes in the same branch and the Decisions section flags when missing. It needs every criterion accepted by Cyril, no new ADR marked Not an ADR or Wrong decision, no live session and a clean worktree. A Check that is failed, timed out, not run or stale (run against an older commit) counts as failing, and needs "Merge with failing Check", recorded on the review and on the `story.merged` event. Merge is Cyril's action, not an agent Gated action. Autopilot merges only under a grant, through the Merge gate, and never a prepare-only Story ([section 13](#13-autopilot)). How the merge commit is written to the local base branch is ADR 0009. **Shipped** ([#155](https://github.com/HighKnow-ai/flywheel/issues/155)). ADR linking shipped with the Decisions section ([#161](https://github.com/HighKnow-ai/flywheel/issues/161)): an ADR accepted in shaping keeps its Epic Proposal and gets no second link. Merge writes no ADR line itself: Flywheel never commits outside a worktree (ADR 0016).

## 9. Codebase plan

([Which existing subsystems are kept, frozen or deleted for the MVP?](https://github.com/HighKnow-ai/flywheel/issues/12), [Evolve the current codebase into the new model, or rebuild a lean core?](https://github.com/HighKnow-ai/flywheel/issues/13), ADR 0003, [Retire .planning/](https://github.com/HighKnow-ai/flywheel/issues/14))

**Path C:** same repo, plumbing kept, a new baseline schema, and the record domain and reshaped surfaces rewritten rather than edited. No data survives. v0.1 can't be upgraded: on first launch an old-schema DB is moved aside and the app starts empty. Identifiers follow `GLOSSARY.md` exactly (tables, Rust types, IPC commands, DTOs, components), with no `task`/`cycle`/`issue` aliases. `task` survives only as the Story checklist.

### Verdicts

| Verdict | Subsystems |
|---|---|
| **Keep** (feature work) | Fleet / search / project rail; Notifications & menu |
| **Keep** (fixes only) | DB + migrations + event log; IPC seam; Sidecar supervision; Claude Code adapter; Worktree lifecycle; Git lock retry / spawn floor; Crash/launch reconciliation; Git truth |
| **Reshape** (rewrite) | Record domain → Roadmap/Milestone/Epic/Story/Proposal; Acceptance criteria; Socratic authoring → shaping; Proposal tray → execution Proposals; Agent run + session UI; Context packet & summaries; Board UI; Item detail; Review & merge; Cycles → Milestone; destructive classifier + shim → deny-list; permission requests/rules → pattern rules |
| **Freeze** | Fan-out dispatcher, File-set scope fence, Launch sheet, Limit gate, Forge integration, Drift detection, Scheduler, Git identity & credentials, Settings surface, UI shell / keyboard / theme / legend, Packaging & release |
| **Delete** | Relay-client crate; Updater with its `release.yml` signing and `latest.json` steps; Provisional tier; unused release scripts (`ax-drive.js`, `verify-bundle-assets.sh`, `apply-tag-version.test.mjs`); `CycleRegion` and cycle UI; drift's cycle scope; `task_file_set_get` / `task_file_set_set`; Compaction; the PreToolUse "prove interception" hook and its bypass tests; `docs/destructive-gate-trust-boundary.md`; the launch-sheet permission-mode picker |

**Freeze rule:** frozen code only gets the minimal changes a reshape forces on it. It is triaged once, at the schema cut. A repair may only re-point it at Stories (`task_id` → `story_id`, same meaning). Anything that needs its meaning changed, or costs more than about half a day, is deleted on the spot and listed in the cut's PR.

### Order

1. **Delete pass**, on the current schema: the Delete list, the dropped gates and UAT, and the code of the reshaped surfaces that will be rewritten. Their history stays in git to borrow from.
2. **Schema cut**, in one Story: the squashed baseline (migrations 0001–0024 become one), the record domain, IPC and DTOs, old-DB move-aside, freeze triage, and the Keep modules re-pointed.
3. **Surfaces in blocker order:** permissions, supervision and execution, shaping, board, review.

**Always green:** every merge compiles and passes CI. The app only has to be usable once supervision lands. There is no dual model and no feature flags. `v0.1.1` stays tagged as the last usable build. A field a later surface needs is added as an ordinary migration after the baseline.

### Gates, UAT and tests

- **Source-scanning gates kept:** `supervisor_cwd`, `handler_roster`, `board_changed_payload`, `no_agent_status_write`, `authority_human_only`, `app_exit_ordering`, `session_closed_call_site`, `termination_atomicity_call_site`, `session_stop_ordering`, `runtime_context_call_sites`, `table_classification`.
- **Gates deleted:** `spine_pin`, `pm_vocabulary_gate`, `estimate_absent`, `priority_is_opt_in`, `brand-rule`, `state-token-gate`, `board-changed-adoption`, the 6 unrun `*.browser.test.tsx` files, and the `?raw` text assertions in the TS finish/polish tests.
- **Gate policy:** no new source-scanning gate unless it protects the core value (human-only acceptance, criteria anchored to Stories).
- **UAT:**
  - *wired into CI (offline, no tokens):* `harness-supervision-gate`, uat-12. Also uat-13, unless fan-out is deleted at freeze triage.
  - *manual, pre-release only:* uat-01, 03, 05, 06, 07, 11. uat-03 is rewritten to the new gated list. The others survive only if they don't exercise the deleted hook or `uncategorized`.
  - *deleted:* uat-08 with `fake-authoring-claude`, 09, 10, 14, 15, and the `uat_authoring_ops` and `uat_seed_ui` bins. `run-all.sh` and the UAT README are cut down to what remains.
- **Tests:** a behaviour test of reshaped code is ported only if it pins an invariant the MVP still holds (human-only acceptance, criteria anchored to a Story, termination atomicity and similar). New code is built test-first.
- **Known latent race:** the unlocked `with_scratch_worktree_root` helper is copied across test files. It is fixed once, in the delete pass.

## 10. Milestones

Each Milestone is a GitHub Milestone, and its exit test is the GitHub Milestone's description.

| # | Milestone | Exit test |
|---|---|---|
| 1 | **Clean cut** | CI is green on a single baseline migration whose tables and types use only glossary names. Launching on a v0.1 database moves it aside and starts empty. Nothing on the Delete list or the dropped-gate and dropped-UAT lists remains in the tree. |
| 2 | **Supervised execution** | A Story written by hand, with criteria and Checks, runs in its own worktree from Start to In review, with Cyril following it in Flywheel. He meets no permission prompt other than Gated actions and remembered-rule first asks, never opens a terminal to see what the agent is doing, and can kill the session and Resume it with nothing lost. |
| 3 | **Shaping** | Cyril takes a one-line idea to an Epic with Ready Stories, each with accepted criteria and Checks, entirely in Flywheel's dock and board. He can also shape a Milestone's exit test and have a roadmap Round propose a change. |
| 4 | **Board and review** | A Story goes from Ready to Merged in Flywheel alone: Cyril sees it on the roster and in Needs you, triages its Proposals in the drawer, and reviews and merges it, handling an ADR it wrote in the Decisions section. |
| 5 | **One-week exit test** | The MVP exit test in [section 1](#1-purpose-and-the-one-week-exit-test) passes, with Autopilot's criteria. [Section 13](#13-autopilot) is built before it. |

The Milestone header of [section 7](#7-the-board-surface) shipped in Milestone 3 rather than 4 ([#106](https://github.com/HighKnow-ai/flywheel/issues/106), Cyril's decision of 2026-10-21), so progress is readable at a glance while Milestone 3 is shaped. The Roadmap strip ships in Milestone 3 too ([#131](https://github.com/HighKnow-ai/flywheel/issues/131), decided when Epic [#60](https://github.com/HighKnow-ai/flywheel/issues/60) was sliced on 2026-10-22), because shaping a Milestone and the roadmap Round need the Roadmap on screen; its ghost rows for Proposals come with the roadmap Round. The rest of the §7 surface (Needs you, Since you last looked and the full roster) stays in Milestone 4.

The backlog for Milestones 1 and 2 is written down to Stories with Acceptance criteria and Checks. Milestones 3 to 5 have Epics with specs, and their Stories are sliced when each one becomes current.

## 11. Licensing and prompt attribution

The desktop app is open source. Shaping prompts adapted from [mattpocock/skills](https://github.com/mattpocock/skills) (MIT) can ship, provided the licence notice ships with them ([How does mattpocock/skills structure each stage, and can Flywheel borrow it?](https://github.com/HighKnow-ai/flywheel/issues/5)). The Story that ships the first prompt adapted closely from it must also:

- add the MIT licence text, with its copyright line, to the repo (for example `LICENSES/mattpocock-skills.txt`)
- add a line naming the source and pointing at that file to a `NOTICE` file at the repo root
- include both in the app bundle's licence notices

## 12. Out of scope

- The rest of v0.2.0 (Phase 15 plans 15-08 to 15-10, Phases 16 to 18): already-merged code is judged by the verdicts above
- PRD as its own record type
- Apple signing, notarisation and a working self-updater
- Teams, cloud, the mobile/web relay, and scaffolding for any of them
- Swappable skill packs
- Scheduled automations, resuming after a limit resets, and a second reviewer agent (Agent review) arrive with Autopilot ([section 13](#13-autopilot)). Everything else in this list stays out
- `claude --resume`, a refusal probe, an automated ADR-contradiction detector
- Moving Flywheel's own plan from GitHub Issues into Flywheel: GitHub stays the plan of record until the MVP exit test passes
- A harness outside Flywheel, Autopilot merging one-way work, Autopilot pushing the production tag, stacking, team use and the cloud phase

## 13. Autopilot

The vocabulary of this section is in `GLOSSARY.md`.

Autopilot is the mode in which an accepted Epic's Stories run, pass their Checks and land through the Merge gate with no one watching. Cyril is needed only for Ideation, accepting an Epic, Escalations, Parked Stories, one-way merges, learning-edge Proposals and the production tag. The pilots are the two pilot projects.

### Authority and grants

- **Principle 3** in `PRODUCT.md` reads: "The Developer decides once, upfront, and can withdraw it." Accepting an Epic Proposal writes a **grant** ([ADR 46](adr/0046-an-accepted-epic-grants-autopilot-its-stories-acts.md)).
- **One Authority module** decides every act for two principals: Cyril, and Autopilot acting under a grant.
- **A grant covers four acts** for the Stories of its Epic: Start; Accept criterion, only on a passing Check in the run of record; Take a correction; Merge through the Merge gate.
- **A grant never covers** a Gated action, a decision on a Proposal, Close Stage, Make Ready, Confirm exit test, Drop, or the merge of a prepare-only Story.
- Every act Autopilot takes records its grant in the event log.
- **Pause** (a project switch) and **Withdraw** (an Epic's grant) let work in flight finish and start nothing new. Pause reads on the Autopilot block of the Andon strip.

### Ideation and Shaping

- **Ideation** is Cyril's conversation with Claude. Every one-way decision is made there: the roadmap Rounds and an Epic's first Stage. A foggy idea becomes a Milestone in Shaping. Ideation files it as a `create_milestone` change with `research_questions`; accepting it writes the Milestone and one Quick Story per question in its Epic "Research questions", and each hand-off comes back in the Milestone's shaping packet.
- **Shaping** is narrowed to Claude's unattended work. It turns Ideation's outcome into Stories with criteria, Checks and blocking edges, and ends in one Epic Proposal.
- Unattended Shaping answers two-way questions itself and lists them as assumptions on the Epic Proposal. A one-way question waits as a Round.
- Under Autopilot, every criterion carries a Check.
- **The Shape check** is the deterministic test an item must pass before Autopilot takes it. It refuses:
  - an open sub-issue;
  - more than about 3 open boxes;
  - an owner or hardware marker;
  - a prose dependency;
  - a missing criterion;
  - an L size estimate, more than 5 criteria, or an oversized Context packet.
- **Blockers** (Stories, Epics and mirrored issues) and **Not-before dates** are fields. The Dispatcher obeys them. They replace the informational "runs after" marker of [section 2](#records) for work under Autopilot.

### The Epic Proposal

- Exceptions come first: a verdict line, a card for each Story that stays with Cyril, then a table and the wave graph.
- It has two actions: **Accept**, and **Send back to Shaping** with a note.
- An exception card fixes its own Story without blocking the rest.
- Accepting it is Cyril's one decision for the Epic. It closes the Epic's Stages, makes its Stories Ready, approves each Story's Spend cap and writes the grant.

### Risk lanes, prepare-only and spend

- **The Risk lane** is contained, wide or one-way. It is classified at Shaping, then again from the real diff.
- **Prepare-only:** a one-way Story, and every change to an owner-guarded doc, is built to In review and never merged by Autopilot.
- A wide Story lands in a Batch of its own.
- **Spend** is a **Spend cap** on the Story, approved with its Epic. The cap sums Run ledger rows, and a session gets `--max-budget-usd` set to what is left. A Story carries a spend line (what Shaping expects it to cost) and the cap; a Story with no cap has no budget flag. A Start with nothing left is refused, and an unattended session that reports spend past the cap parks its Story. A ledger row is an `estimate` (a session's reported cost) or `measured`.

### Running and landing

- **One Story is one unattended `claude -p` session** in its own checkout. An unattended session reports each request through the permission prompt tool. The core allows what a standing rule allows, and any other request parks the Story ([ADR 48](adr/0048-one-session-policy-decides-ask-deny-or-park.md)). Both the Developer's Start and the Dispatcher launch through one interface ([ADR draft 2](autopilot/adr-drafts/2-a-story-launches-from-the-core-attended-or-unattended.md)).
- **The session cap** is fleet-wide (default 4), with round-robin between projects. Autopilot slows on a rate-limit warning, holds on a rejection until the reset, and starts nothing past 70% of the weekly limit. Resuming after the reset is Autopilot's, not Cyril's.
- **The Dispatcher** starts the next Ready Story within the cap.
- **The Batcher** puts green Stories on one branch, behind one pull request and one Merge gate run. A Landing carries 1 to N Stories, and Cyril's Merge is a Landing of one ([ADR 51](adr/0051-a-landing-carries-one-or-more-stories.md)).
- **On a red Batch**, the Batcher removes the Story the failure traces to, or splits the Batch in half. A removed Story gets a **Correction record**. After 3 corrections the Story escalates.
- **Autopilot is a pure plan** applied on the cold tick ([ADR 50](adr/0050-autopilot-is-a-pure-plan-applied-on-the-cold-tick.md)).
- **Agent review** is a second reviewer agent that reads the diff after the Checks pass. Its verdict goes to the Run ledger.

### The correction loop and Escalation

- A Story that fails at In review goes back to Running with a Correction record: the verdict, the reason, the evidence and the scope of the fix.
- A third correction raises an **Escalation**, a Needs you item, because the Story rather than its session is wrong.
- **Parked** is a Story set aside because it needs a one-way decision that no record answers. Its reason is the request.
- **The Run ledger** is one append-only record of every Check result, Agent review, Merge gate result, Correction record and skip. It replaces `check_runs` and keeps ADR 0012's meaning ([ADR 47](adr/0047-the-run-ledger-holds-every-verdict.md)). A core write returns its change notices ([ADR 45](adr/0045-every-board-emit-goes-through-one-checked-host-loop.md)).

### Needs you kinds and the board

- An **Autopilot band** sits above the roster. One Autopilot block in the Andon strip carries Pause.
- New Needs you kinds, with their rank in the list of [section 2](#needs-you): Escalated (2), Parked (3), Epic Proposal (5) and Yours (7). "Yours" is a prepare-only Story waiting for Cyril's merge.
- Autopilot never uses yellow.

### The Issue mirror and intake

- The board stays the store of record. The **Issue mirror** copies accepted records only, through a write outbox.
- An edit on the forge to a field the board owns is put back, and filed as a Proposal. Forge comments notify only. Artefacts cite `#N`.
- An issue opened on the forge becomes an **Intake Proposal**, decided in Triage. Outside text reaches an agent only as Cyril's accepted rewrite. "main is red" skips Triage.
- To **Adopt** an issue is to make it the mirror of a new board record. It keeps its number.

### Onboarding and Conventions

- Onboarding ends in one dry-run report that Cyril accepts. Open issues are adopted, then reshaped. Adoption skips an issue labelled `ready-for-human`, `wayfinder` or `wayfinder:*`, `needs-info`, `needs-triage` or `wontfix`, and an issue with sub-issues (owner's decision, 2026-11-30).
- `.flywheel/adapter.json` holds the **Project adapter**: the isolated checkout, scoped checks, Batch landing, the Merge gate status and the Risk lane rules. Flywheel's hooks are wired into the repo's hook manager.
- The file is version 1 with four keys: `version`, `entry` (how to call the adapter's JSON entry), `landing` and `lane`. The core reads it when a project is registered, from the default branch as committed (`origin/<default>`, or the local branch when the remote has none), never from the working tree, and its `landing` and `lane` fill the project's landing and lane commands. A file that breaks a rule is refused whole, with its reason. A change to the file is one-way: the lane rules never lower it, so only the Developer merges it. The landing check applies this rule to a project with no lane command too, so the Story that first adds the file is never merged by Autopilot.
- Onboarding does not edit the hook manager. It creates a prepare-only Story that wires the hooks into the manager it finds (Lefthook, Husky or plain git hooks). The default branch is what `git ls-remote --symref origin HEAD` names.
- The default **Conventions** are criterion ↔ Check and issue ↔ artefact, plus decision ↔ test once a repo keeps ADRs.
  Onboarding finds or defaults them (`discover_conventions`) and the Developer turns one off per project. A breach is a finding in a Story's review and in the retro pass's input (the project-level findings, one lint-rule candidate per Convention); it never blocks a merge. An ADR marked `enforceable: false` is exempt from decision ↔ test, and the dry-run report counts those.
- **The retro pass** runs weekly and on every Escalation. Run results become permanent constraints only as Proposals that Cyril accepts: the **learning edge**.

### The Project adapter contract

The adapter gives Flywheel: a verdict of the Merge gate that a program can read, a Risk lane classifier, a Batch built from local branches, one entry point that speaks JSON, and unattended sessions. The first pilot project builds these on its own side, in this order, and the gate verdict has the longest lead time.

### Build order

The first Epic lands this section and the ADR drafts. Each draft is numbered into `docs/adr/` by the Story that builds it, with its tests (ADR 0002). Then:

1. the deepenings that change no behaviour (drafts 2, 3 with one Story per Landing, and 7);
2. authority, the ledger and the session policy (drafts 1, 5 and 6);
3. the Autopilot tick (draft 4);
4. the surfaces and unattended Shaping, beside the mirror and onboarding.
