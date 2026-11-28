/**
 * Autopilot lands an Epic with no click (#2115, ADRs 0050 to 0052) as a flow. The developer accepts the Epic Proposal
 * of one Epic, and that is the last thing they do: its four Stories start, hand off, join one Batch, land as one
 * pull request that the stub forge merges, and the board shows them Merged. A second Epic runs the same way, but its
 * Batch's Merge gate goes red on the file of one Story: Autopilot closes the request, removes that Story with a
 * Correction, lands the other three as a new pull request, and starts a new session of the removed Story. The doc is
 * `docs/flows/autopilot-epic.md`.
 *
 * Only the agent and `gh` are scripted (`agents/autopilot-agent.ts`, `agents/autopilot-forge-stub.ts`). The core ticks
 * Autopilot every second instead of every minute (`FLYWHEEL_AUTOPILOT_TICK_MS`). The trace holds the developer's two
 * Accepts and each hand-off: a Story's Task is seeded, so the hand-off is the agent's one board call, and four
 * sessions at once leave one trace in any order.
 */
import { expect, test } from "@playwright/test";
import { flow } from "../fixtures";
import { seedAutopilotBoard } from "../seed";
import { AUTOPILOT_AGENT, AUTOPILOT_ENV } from "../agents/autopilot-agent";
import { makeAutopilotForge } from "../agents/autopilot-forge-stub";

const forge = makeAutopilotForge();
test.afterAll(() => forge.remove());

type Board = Awaited<ReturnType<typeof seedAutopilotBoard>>;
let board: Board;

interface StoryRow {
  id: string;
  key: string;
  state: string;
}

/** Two minutes: ticks of one second, three sessions at a time, and `git` and `gh` between them. */
const LANDS = { timeout: 120_000 };

flow(
  "an accepted Epic's Stories run, batch and land with no click, and a red Batch removes one Story and lands the rest",
  {
    doc: "autopilot-epic.md",
    agentScript: AUTOPILOT_AGENT,
    agentEnv: { ...AUTOPILOT_ENV, FLYWHEEL_FORGE_PATH: forge.dir },
    seed: async (core) => {
      board = await seedAutopilotBoard(core);
    },
  },
  async ({ page, core, open, shot }) => {
    const states = async (epicId: string) =>
      Object.fromEntries((await core.call<StoryRow[]>("story_list", { epicId })).map((s) => [s.key, s.state]));
    const handoffs = () => core.trace().filter((s) => s.label === "handoff").length;
    const accept = async (title: string) => {
      await open();
      await page.getByRole("button", { name: new RegExp(`^Open FLY-\\d+ ${title} and its Rounds$`) }).click();
      await page.getByRole("button", { name: /^Accept: start FLY-\d+ now$/ }).click();
    };

    // The first Epic: the Accept is the developer's only act.
    const [first, second] = board.epics;
    await accept(first.title);
    await expect
      .poll(() => states(first.id), LANDS)
      .toEqual(Object.fromEntries(first.stories.map((s) => [s.key, "merged"])));
    expect(handoffs()).toBe(4);
    expect(forge.calls().filter((c) => c.startsWith("pr create"))).toHaveLength(1);
    await open();
    // Both Epics belong to one Milestone, so its count runs over the eight Stories.
    const merged = (done: number) => page.getByRole("listitem", { name: `${done} of 8 Stories merged`, exact: true });
    await expect(merged(4)).toBeVisible();
    await shot("first-epic-merged");

    // The second Epic: the gate fails on the file of its second Story.
    const culprit = second.stories[1];
    forge.failGateOn(`src/${culprit.key}.txt`);
    await accept(second.title);
    await expect
      .poll(() => states(second.id), LANDS)
      .toEqual(Object.fromEntries(second.stories.map((s) => [s.key, s.key === culprit.key ? "in_review" : "merged"])));
    // Four hand-offs of the first Epic, four of the second, and the removed Story's session after its Correction.
    expect(handoffs()).toBe(9);
    const calls = forge.calls();
    expect(calls.filter((c) => c.startsWith("pr create"))).toHaveLength(3);
    expect(calls.filter((c) => c.startsWith("pr close"))).toHaveLength(1);
    await open();
    await expect(merged(7)).toBeVisible();
    await shot("second-epic-corrected");
  },
);
