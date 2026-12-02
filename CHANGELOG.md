# Changelog

Every release of Flywheel, newest first. A release is the tag `vX.Y.Z`, and its release page
carries its section here. Entries are written in the change that makes them, in words a Flywheel
user would recognise. Releases up to v0.1.2 are described on their release pages only.

## Unreleased

## 0.5.0 — 2026-12-02

- Security: the release check refuses a .dmg signed by another team. It requires HighKnow's Team ID,
  committed in `scripts/release/team-id`, and not just any Developer ID.
- Fixed: onboarding no longer creates the hook Story when Flywheel's hooks already run, through
  `core.hooksPath` or through the hook manager's own files. For plain git hooks it creates no Story at
  all, because `.git/hooks` is outside version control. The report says how the hooks run, or why they
  are not installed.
- The onboarding report says when a project is a folder of a larger repository. It names the folder and
  the repository, and says that the adapter file, the hook manager and the Conventions are read from
  that folder.

## 0.4.0 — 2026-11-30

- **Autopilot.** When you accept an Epic Proposal, you grant Autopilot that Epic's Stories. Autopilot
  starts them, batches the Stories that are ready, and lands each Batch through your forge with no
  click. When a Batch goes red, Autopilot removes the Story that broke it and lands the rest. Each
  run, check and decision is written to the Run ledger. The board shows what Autopilot does in its
  band, and what waits on you under Needs you.
- **Spend caps.** Each Story has a spend line and a cap, approved with its Epic. A session gets
  the budget that is left. Autopilot skips a Story whose cap is spent and says so.
- **Unattended Shaping.** After Ideation, you can hand an Epic in Shaping to Autopilot. It answers
  each two-way question with its recommendation and lists each answer as an assumption on the Epic
  Proposal. A one-way question still waits for you. Only you can withdraw a hand-over.
- **A Story has a size and a Risk lane.** Shaping estimates each Story as S, M or L, and the Shape
  check splits an L. Shaping guesses each Story's Risk lane from the paths it names, and the landing
  check reads it again from the real diff. The Epic Proposal shows each Story's size and lane.
- **Story blockers.** A Story can wait on another Story or Epic, and Autopilot starts it only after
  them.
- **A foggy idea** becomes a Milestone in Shaping. Its research questions run as Quick Stories, and
  their answers feed the Milestone's shaping.
- **The Issue mirror.** A project can mirror its Stories, Epics and Milestones to GitHub issues, and
  take new issues in as Intake Proposals. A Landing's pull request carries a `Refs #N` line for each
  mirrored Story.
- **Onboarding.** A project's menu opens an onboarding report: the adapter's self-test, the sandbox
  policy, the Conventions, the hook wiring, and the open issues it would adopt. It changes nothing
  until you accept it, and it applies only what it showed you. It does not adopt trackers, wayfinder
  issues, or issues labelled `ready-for-human`, `needs-info`, `needs-triage` or `wontfix`.
- **`.flywheel/adapter.json`** names a project's adapter: its JSON entry, its landing command and
  its lane command. Flywheel reads it from the default branch as committed. A change to it is
  one-way, so Autopilot never merges one.
- **The retro pass** reads the Run ledger once a week and after each Escalation, and files at most
  three learning-edge Proposals, each citing its evidence. One of them compares Story sizes with how
  long their sessions took.
- Each session's turns and duration show in the Run ledger.
- Fixed: a Story could stay Running with no session behind it, holding Autopilot's start slot, when
  its agent handed off very quickly or the database was busy.
- Fixed: a release is published only once its tag resolves.

## 0.3.2 — 2026-11-27

- Merge now lands a Story by pull request by default. Each project has a landing mode: a pull
  request on GitHub or a merge request on GitLab, a landing command that you name, or the local
  merge for a project with no forge. The old local merge left a commit that a repository with
  pull requests only could not take. A Story shows a Landing state and a Landing panel with a
  "Check now" button. Flywheel also polls the request and marks the Story merged when the forge
  merges it. Merge keeps the same refusals in every mode.
- You can send a note to a running Story session. The Story view shows each note as Sent,
  Delivered or Not delivered. The agent receives the note at its next turn boundary, never in the
  middle of a tool call.
- The board's top bar has a Quick Story button. One text field writes a Story in the project's
  "Quick Stories" Epic and starts it.
- A project can list untracked files in `.flywheel/worktree-include`. A new Story worktree gets a
  copy of each plain line, or a link for each `link: path` line. Use this for `.env` or
  `node_modules`. When a failed Check looks like a missing install, the review card shows a
  "Dependencies missing" line.
- You can rename a project from its menu in the rail.
- A project can declare a sandbox policy in the `sandbox` block of its `.claude/settings.json`.
  Flywheel then starts every session of that project under the policy, with a strict network
  allowlist and only its own MCP server. Flywheel refuses a session that does not start with the
  sandbox on. A project with no policy starts as before.
- An app opened from the Finder now gives the agent the same `CLAUDE_CONFIG_DIR` as your login
  shell. Before, the agent could read a different and expired Claude login than the one in your
  terminal. Flywheel ignores a value that is not an absolute path.
- Flywheel no longer depends on `chrono` and `chrono-tz`, which RustSec marks as unmaintained.
  It now uses `jiff`. Stored timestamps keep the same text format. The lockfile also takes `url`
  2.5.9, which fixes RUSTSEC-2026-0592 (unbounded recursion on nested `blob:` URLs). You can
  check both with `cargo deny check`.
- A loading placeholder that has not yet appeared on screen no longer shows when its data is
  already in. Before, a slow first frame could put a placeholder over the loaded content for a
  third of a second.

## 0.2.0 — 2026-11-06

- Each file attached to a release now carries a GitHub artifact attestation, and the release
  carries a CycloneDX SBOM listing what the app is built from. To check that a download came from
  this repository's release workflow, run
  `gh attestation verify <file> --repo HighKnow-ai/flywheel`. The README's "Verifying a download"
  section has the details.
- The Roadmap and a Story's Acceptance criteria no longer jump when a slow first load finishes.
  Their rows used to appear below the loading placeholder and move up when it left.

## 0.1.3 — 2026-10-29

- If you installed 0.1.1, download this release by hand. 0.1.1 looks for updates in a file that
  releases no longer publish, so it will not offer this one.
- A panel whose data arrives just as its loading placeholder is due no longer flashes: it used to
  draw, vanish behind the placeholder and draw again, replaying its entrance and losing keyboard
  focus. And a loading placeholder, once shown, now gives way after 350 ms instead of 400.
