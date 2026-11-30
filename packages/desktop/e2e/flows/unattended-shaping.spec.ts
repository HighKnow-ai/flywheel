/**
 * Unattended Shaping (#2117, ADR 55) as a flow, the exit test of the issue. The developer shapes a one-line Epic
 * through Stage 1, closes it and hands the Epic to Autopilot. Stages 2 and 3 run with nobody at the screen: the
 * scripted session asks two two-way questions and one one-way question. Autopilot answers the two-way ones with
 * the recommendation and records an assumption for each. The one-way question waits as a Round, and the
 * developer's answer to it is the only answer they give. The Epic ends as one Epic Proposal that lists both
 * assumptions, with two Stories that each have a Check. The doc is `docs/flows/unattended-shaping.md`.
 *
 * Only the agent is scripted (`agents/unattended-shaping-agent.ts`). The core ticks Autopilot every second.
 */
import { expect, type Page } from "@playwright/test";
import { flow } from "../fixtures";
import { seedLaneShapingBoard, type Board } from "../seed";
import {
  CHECKS,
  ONE_WAY,
  STORIES,
  TWO_WAY,
  UNATTENDED_SHAPING_AGENT,
  UNATTENDED_SHAPING_ENV,
} from "../agents/unattended-shaping-agent";

const EPIC = "FLY-1 Parse a file with a bad line";

/** Two sessions and the ticks between them. */
const SHAPES = { timeout: 60_000 };

let board: Board;

interface Shaping {
  stages: { kind: string; state: string }[];
  rounds: {
    number: number;
    state: string;
    waitingOnYou: boolean;
    questions: { number: number; title: string; answer: string | null }[];
  }[];
}

interface StoryRow {
  id: string;
  title: string;
  state: string;
}

interface ProposalRow {
  title: string;
  size: string | null;
  lane: { lane: string; source: string } | null;
}

interface CriterionRow {
  statement: string;
  check: { command: string } | null;
}

/** Close the open Stage through its confirmation. */
async function closeStage(page: Page, confirm: string) {
  const close = page.getByRole("button", { name: "Close Stage" });
  await expect(close).toHaveAttribute("aria-disabled", "false");
  await close.click();
  const dialog = page.getByRole("alertdialog");
  await dialog.getByRole("button", { name: confirm }).click();
  await expect(dialog).toBeHidden();
}

flow(
  "a one-line Epic is shaped unattended: two-way questions are assumed, the one-way one is the developer's only answer",
  {
    doc: "unattended-shaping.md",
    agentScript: UNATTENDED_SHAPING_AGENT,
    agentEnv: UNATTENDED_SHAPING_ENV,
    seed: async (core) => {
      board = await seedLaneShapingBoard(core);
    },
  },
  async ({ page, core, open, shot }) => {
    const shaping = () => core.call<Shaping>("epic_shaping_rounds", { epicId: board.epicId });
    const round = () => page.getByRole("heading", { name: /^Round 1\b/ }).locator("xpath=ancestor::section[1]");
    await open();

    // Ideation: the developer closes Stage 1, then hands the Epic over. That is the last decision on its content.
    await page.getByRole("button", { name: `Shape ${EPIC}` }).click();
    await page.getByRole("button", { name: `Open ${EPIC} and its Rounds` }).click();
    await closeStage(page, "Close and start Slice into Stories");
    await page.getByRole("button", { name: "Hand to Autopilot" }).click();
    await expect(page.getByText("Handed to Autopilot")).toBeVisible();

    // The one-way question waits for the developer; Autopilot has answered the two two-way ones.
    await expect(round().getByText("Waiting on you")).toBeVisible(SHAPES);
    await expect(round().getByText("2 of 3 answered")).toBeVisible();
    const accept = round().getByRole("button", { name: /^Accept the recommended answer to question/ });
    await expect(accept).toHaveCount(1);
    await expect(accept).toHaveAccessibleName("Accept the recommended answer to question 3");
    await expect(round().getByText(ONE_WAY.question)).toBeVisible();
    const held = (await shaping()).rounds;
    expect(held).toHaveLength(1);
    expect(held[0].questions.map((q) => [q.title, q.answer !== null])).toEqual([
      [TWO_WAY[0].title, true],
      [TWO_WAY[1].title, true],
      [ONE_WAY.title, false],
    ]);
    expect((await shaping()).stages.find((s) => s.state === "open")?.kind).toBe("slice");
    await shot("one-way-round-held");

    // The developer's answer to it releases the session, which files the Stories.
    await accept.click();
    await expect.poll(async () => (await shaping()).rounds[0].state, SHAPES).toBe("answered");

    // Autopilot closes Stage 2, runs Stage 3 and submits: the Epic comes back as one Epic Proposal.
    await expect(
      page.getByRole("heading", { level: 2, name: "Autopilot can take 2 of 2 Stories on its own." }),
    ).toBeVisible(SHAPES);
    const assumptions = page.getByRole("region", { name: "Assumptions" });
    await expect(assumptions.getByRole("heading", { level: 3 })).toHaveText("2 assumptions Shaping made");
    const items = assumptions.getByRole("listitem");
    await expect(items).toHaveCount(TWO_WAY.length);
    for (const [i, q] of TWO_WAY.entries()) {
      await expect(items.nth(i)).toContainText(q.title);
      await expect(items.nth(i)).toContainText(`Assumed: ${q.recommended}`);
      await expect(items.nth(i)).toContainText(`Because ${q.because}`);
    }
    await expect(assumptions).not.toContainText(ONE_WAY.title);
    for (const story of STORIES) {
      const row = page.getByRole("row", { name: new RegExp(story.title) });
      await expect(row).toContainText("1/1");
      await expect(row.getByRole("cell").nth(3)).toHaveText(story.size);
      await expect(row.getByRole("cell").nth(4)).toContainText(
        story.lane === "wide" ? "Wide · guessed" : "Contained · guessed",
      );
    }
    // Nothing waits on the developer any more: no Round, and nothing in the project's Waiting on you.
    expect((await shaping()).rounds.filter((r) => r.waitingOnYou)).toHaveLength(0);
    const waiting = await core.call<{ blockedCount: number; waitingEpicIds: string[] }>("board_blocked_summary", {
      projectId: board.projectId,
    });
    expect(waiting).toMatchObject({ blockedCount: 0, waitingEpicIds: [] });
    await shot("epic-proposal");

    // On the board: one Round, answered; two Stories, each with one criterion and its Check; one Epic Proposal.
    const finished = await shaping();
    expect(finished.rounds).toHaveLength(1);
    expect(finished.rounds[0].state).toBe("answered");
    expect(finished.rounds[0].questions.every((q) => q.answer !== null)).toBe(true);
    const stories = await core.call<StoryRow[]>("story_list", { epicId: board.epicId });
    expect(stories.map((s) => s.title)).toEqual(STORIES.map((s) => s.title));
    for (const [i, story] of stories.entries()) {
      const criteria = await core.call<CriterionRow[]>("criterion_list", { storyId: story.id });
      expect(criteria.map((c) => c.check?.command)).toEqual([CHECKS[i]]);
    }
    const proposal = await core.call<{
      assumptions: { title: string; answer: string }[];
      stories: ProposalRow[];
      verdict: { total: number };
    }>("epic_proposal_get", { epicId: board.epicId });
    expect(proposal.verdict.total).toBe(2);
    expect(proposal.stories.map((s) => [s.title, s.size, s.lane])).toEqual(
      STORIES.map((s) => [s.title, s.size, { lane: s.lane, source: "shaping" }]),
    );
    expect(proposal.assumptions.map((a) => [a.title, a.answer])).toEqual(TWO_WAY.map((q) => [q.title, q.recommended]));

    // No other question reached the developer: the one answer is the only answer they gave.
    expect(
      core
        .trace()
        .filter((s) => s.label.startsWith("round_"))
        .map((s) => `${s.from}:${s.label}`),
    ).toEqual(["agent:round_post", "ui:round_accept"]);
  },
);
