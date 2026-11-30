/**
 * Boards the flows start from, written through the app's own commands, as the UI would write them
 * (and as `uat_review_ops seed-review` and `uat_shaping_ops` write them for the UAT scripts).
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import type { Core } from "./core";

interface Id {
  id: string;
  key?: string;
}

export interface Board {
  projectId: string;
  milestoneId: string;
  epicId: string;
  epicKey: string;
  storyId?: string;
  storyKey?: string;
}

/** A project on the scratch repository, with a Milestone to hang Epics on. */
async function project(core: Core): Promise<Pick<Board, "projectId" | "milestoneId">> {
  const p = await core.call<Id>("project_register", { name: "Threadfin", repoPath: core.project, keyPrefix: "FLY" });
  const m = await core.call<Id>("milestone_create", { projectId: p.id, title: "Board and review", exitTest: null });
  return { projectId: p.id, milestoneId: m.id };
}

/** UAT 19's board: Epic "Parsing" (Ready) with one Ready Story "Parser" and its two criteria. */
export async function seedReviewBoard(core: Core): Promise<Board> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title: "Parsing" });
  await core.call("epic_update", {
    epicId: epic.id,
    title: "Parsing",
    problem: "One bad line stops the parse",
    scope: "The parser",
    outOfScope: null,
    exitTest: "A file with a bad line parses, and the error names the line",
  });
  await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
  const story = await core.call<Id>("story_write_by_hand", {
    epicId: epic.id,
    title: "Parser",
    description: null,
    criteria: [
      { statement: "The parser lives in src/parser.rs", checkCommand: "test -f src/parser.rs" },
      { statement: "A parse error names the line", checkCommand: null },
    ],
  });
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", storyId: story.id, storyKey: story.key };
}

/**
 * UAT 18's board: UAT 19's, and a second Milestone after the Current one, because a New Epic
 * Proposal lands on the Milestone after it.
 */
export async function seedProposalsBoard(core: Core): Promise<Board> {
  const board = await seedReviewBoard(core);
  await core.call("milestone_create", { projectId: board.projectId, title: "Later", exitTest: null });
  return board;
}

/**
 * UAT 17's board: Milestone "Shaping", still in Shaping, with two Ready Epics that carry an exit test,
 * and a Milestone after it for a roadmap Round to place new work in.
 */
export async function seedRoadmapBoard(core: Core): Promise<Board & { epics: Id[]; laterMilestoneId: string }> {
  const p = await core.call<Id>("project_register", { name: "Threadfin", repoPath: core.project, keyPrefix: "FLY" });
  const m = await core.call<Id>("milestone_create", {
    projectId: p.id,
    title: "Shaping",
    exitTest: "Cyril takes a one-line idea to Ready Stories in Flywheel",
  });
  const later = await core.call<Id>("milestone_create", {
    projectId: p.id,
    title: "Board and review",
    exitTest: "A Story merges in Flywheel alone",
  });
  const epics: Id[] = [];
  for (const [title, exitTest] of [
    ["Rounds", "A Round is answered on the board"],
    ["Roadmap strip", "The Roadmap reads at a glance"],
  ]) {
    const epic = await core.call<Id>("epic_create", { milestoneId: m.id, title });
    await core.call("epic_update", {
      epicId: epic.id,
      title,
      problem: null,
      scope: null,
      outOfScope: null,
      exitTest,
    });
    // Confirming an exit test needs every Story Merged or Dropped. A Merge needs a real branch, which
    // the review flow covers, so each Epic's one Story is Dropped.
    const story = await core.call<Id>("story_create", { epicId: epic.id, title: `${title}: the one slice` });
    await core.call("story_drop", { storyId: story.id });
    await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
    epics.push(epic);
  }
  return {
    projectId: p.id,
    milestoneId: m.id,
    epicId: epics[0].id,
    epicKey: epics[0].key ?? "",
    epics,
    laterMilestoneId: later.id,
  };
}

/** UAT 12's board: one Ready Epic with three Ready Stories, each with one criterion and no Check. */
export async function seedFleetBoard(core: Core): Promise<Board & { stories: Id[] }> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title: "Fleet" });
  await core.call("epic_update", {
    epicId: epic.id,
    title: "Fleet",
    problem: "Runs overlap",
    scope: "Three runs",
    outOfScope: null,
    exitTest: "The fleet reads every run",
  });
  await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
  const stories: Id[] = [];
  for (const title of ["Alpha", "Bravo", "Charlie"]) {
    stories.push(
      await core.call<Id>("story_write_by_hand", {
        epicId: epic.id,
        title,
        description: null,
        criteria: [{ statement: `${title} runs`, checkCommand: null }],
      }),
    );
  }
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", stories };
}

/** The monorepo flow's board: one Ready Story with one Check, on a project in the `flywheel/` folder. */
export async function seedMonorepoBoard(core: Core): Promise<Board> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title: "Parsing" });
  await core.call("epic_update", {
    epicId: epic.id,
    title: "Parsing",
    problem: "One bad line stops the parse",
    scope: "The parser",
    outOfScope: null,
    exitTest: "A file with a bad line parses",
  });
  await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
  const story = await core.call<Id>("story_write_by_hand", {
    epicId: epic.id,
    title: "Parser",
    description: null,
    criteria: [{ statement: "The parser lives in src/parser.rs", checkCommand: "test -f src/parser.rs" }],
  });
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", storyId: story.id, storyKey: story.key };
}

/**
 * Issue #1844's board: the monorepo board's one Ready Story, on a project that lists untracked files in
 * `.flywheel/worktree-include`: a `.env` to copy and a `node_modules` folder to link. The files are untracked
 * in the project, as a real `.env` and `node_modules` are. Three Checks: one needs the copied `.env`, one the
 * linked `node_modules`, and one a program nobody installed, so it fails the way a missing install does.
 */
export async function seedWorktreeIncludeBoard(core: Core): Promise<Board> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title: "Running" });
  await core.call("epic_update", {
    epicId: epic.id,
    title: "Running",
    problem: "A worktree has no .env",
    scope: "The app starts",
    outOfScope: null,
    exitTest: "The app starts in a worktree",
  });
  await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
  const story = await core.call<Id>("story_write_by_hand", {
    epicId: epic.id,
    title: "Parser",
    description: null,
    criteria: [
      { statement: "The app reads its token", checkCommand: "grep -q TOKEN=abc .env" },
      { statement: "The app finds its dependency", checkCommand: "test -f node_modules/dep/index.js" },
      { statement: "The app runs its test tool", checkCommand: "vitest-that-nobody-installed run" },
    ],
  });
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", storyId: story.id, storyKey: story.key };
}

/** UAT 16's board: one Epic in Shaping, with no Story, the one-line idea that Shape starts from. */
export async function seedShapingBoard(core: Core): Promise<Board> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", {
    milestoneId: base.milestoneId,
    title: "Parse a file with a bad line",
  });
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "" };
}

const LANE_ADAPTER = `#!/bin/sh
[ "$1" = lane ] || exit 2
shift
for p in "$@"; do
  case "$p" in
    infra/*) echo '{"lane":"wide","rule":"names a path under infra/"}'; exit 0 ;;
  esac
done
echo '{"lane":"contained","rule":"names paths under src/ only"}'
`;

/**
 * The shaping board with a lane command, as production gets one: `.flywheel/adapter.json` is committed to the
 * default branch, here with a script that calls a path under `infra/` wide and any other contained, before the
 * project is registered.
 */
export async function seedLaneShapingBoard(core: Core): Promise<Board> {
  const dir = path.join(core.repo, ".flywheel");
  fs.mkdirSync(dir, { recursive: true });
  const command = "sh .flywheel/adapter.sh";
  fs.writeFileSync(
    path.join(dir, "adapter.json"),
    JSON.stringify({ version: 1, entry: command, landing: `${command} land`, lane: `${command} lane` }),
  );
  fs.writeFileSync(path.join(dir, "adapter.sh"), LANE_ADAPTER);
  const git = (...args: string[]) =>
    execFileSync("git", [
      "-C",
      core.repo,
      "-c",
      "user.name=Flywheel e2e",
      "-c",
      "user.email=e2e@flywheel.test",
      ...args,
    ]);
  git("add", ".flywheel/adapter.json", ".flywheel/adapter.sh");
  git("commit", "-m", "Add the adapter");
  git("push", "origin", "main");
  return seedShapingBoard(core);
}

/**
 * The merge-guards board: one Ready Epic with two Ready Stories, each with one criterion and one Check. Alpha's
 * Check (`test -f alpha.txt`) is never met by its agent, so Alpha reaches review with a failing Check. Bravo's
 * Check is met, but its agent writes `shared.txt`, which the flow then writes on `main` too, so Bravo reaches
 * review with a merge conflict. Their keys are FLY-2 and FLY-3, which the agent script reads.
 */
export async function seedMergeGuardsBoard(core: Core): Promise<Board & { stories: Id[] }> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title: "Guards" });
  await core.call("epic_update", {
    epicId: epic.id,
    title: "Guards",
    problem: "A merge can lose work",
    scope: "Two Stories",
    outOfScope: null,
    exitTest: "A merge that is not safe says so",
  });
  await core.call("epic_set_state", { epicId: epic.id, to: "ready" });
  const stories: Id[] = [];
  for (const [title, statement, checkCommand] of [
    ["Alpha", "Alpha leaves its mark in alpha.txt", "test -f alpha.txt"],
    ["Bravo", "Bravo reads the shared file", "test -f shared.txt"],
  ] as const) {
    stories.push(
      await core.call<Id>("story_write_by_hand", {
        epicId: epic.id,
        title,
        description: null,
        criteria: [{ statement, checkCommand }],
      }),
    );
  }
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", stories };
}

/**
 * An Epic Proposal waiting for the Developer: Epic "Parse a file with a bad line" in Shaping with three
 * Stories in Shaping. "Parser" and "Writer" have a Check, "Reporter" has a criterion with no Check.
 * Shaping handed it over with `epic_proposal_submit`.
 */
export async function seedEpicProposalBoard(core: Core): Promise<Board & { stories: Id[] }> {
  const base = await project(core);
  const epic = await core.call<Id>("epic_create", {
    milestoneId: base.milestoneId,
    title: "Parse a file with a bad line",
  });
  const stories: Id[] = [];
  for (const [title, statement, checkCommand] of [
    ["Parser", "The parser lives in src/parser.rs", "test -f src/parser.rs"],
    ["Reporter", "A parse error reads well", null],
    ["Writer", "The writer keeps the file's order", "true"],
  ] as const) {
    const story = await core.call<Id>("story_create", { epicId: epic.id, title });
    const criterion = await core.call<Id>("criterion_create", { storyId: story.id, statement });
    if (checkCommand) await core.call("check_set", { criterionId: criterion.id, command: checkCommand });
    stories.push(story);
  }
  await core.call("epic_proposal_submit", { epicId: epic.id });
  return { ...base, epicId: epic.id, epicKey: epic.key ?? "", stories };
}

/**
 * An Epic under Autopilot: the Epic Proposal board, accepted, so the Epic holds one live grant and two of its
 * three Stories are Ready.
 */
export async function seedAutopilotEpicBoard(core: Core): Promise<Board & { stories: Id[] }> {
  const board = await seedEpicProposalBoard(core);
  const reporter = board.stories[1];
  if (reporter) await core.call("epic_proposal_choose", { storyId: reporter.id, choice: "shaping" });
  await core.call("epic_proposal_accept", { epicId: board.epicId });
  return board;
}

/**
 * The Autopilot flow's board: a project that lands by pull request on GitHub, and two Epics in Shaping, each handed
 * over with `epic_proposal_submit`. Each Epic has four Stories with one criterion, one Check that passes and one open
 * Task, so an agent that commits and hands off passes. Four Stories close a Batch at once.
 */
export async function seedAutopilotBoard(core: Core): Promise<{
  projectId: string;
  epics: { id: string; key: string; title: string; stories: { id: string; key: string }[] }[];
}> {
  const base = await project(core);
  await core.call("project_landing_set", {
    projectId: base.projectId,
    mode: "pull_request",
    command: null,
    forge: "github",
    method: "squash",
  });
  const epics = [];
  for (const [title, names] of [
    ["Parse a file", ["Lexer", "Parser", "Printer", "Walker"]],
    ["Report an error", ["Line", "Column", "Hint", "Colour"]],
  ] as const) {
    const epic = await core.call<Id>("epic_create", { milestoneId: base.milestoneId, title });
    const stories: { id: string; key: string }[] = [];
    for (const name of names) {
      const story = await core.call<Id>("story_create", { epicId: epic.id, title: name });
      const criterion = await core.call<Id>("criterion_create", { storyId: story.id, statement: `${name} works` });
      await core.call("check_set", { criterionId: criterion.id, command: "true" });
      await core.call("task_add", { storyId: story.id, title: `Write ${name}` });
      stories.push({ id: story.id, key: story.key ?? "" });
    }
    await core.call("epic_proposal_submit", { epicId: epic.id });
    epics.push({ id: epic.id, key: epic.key ?? "", title, stories });
  }
  return { projectId: base.projectId, epics };
}
