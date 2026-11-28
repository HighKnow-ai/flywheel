/**
 * Accepting an Epic Proposal (#2116) as a flow. Shaping handed over an Epic with three Stories, one of them
 * with a criterion that has no Check. The developer opens the Epic, reads the verdict and the exception card,
 * sends the card's Story back to Shaping for a Check and accepts: the Epic is Ready and holds one grant, the
 * two other Stories are Ready, and the Story with no Check stays in Shaping. The doc is
 * `docs/flows/epic-proposal.md`.
 */
import { expect } from "@playwright/test";
import { flow } from "../fixtures";
import { seedEpicProposalBoard, type Board } from "../seed";

let board: Board & { stories: { id: string; key?: string }[] };

interface StoryRow {
  id: string;
  title: string;
  state: string;
}

flow(
  "an Epic Proposal is accepted: one grant, two Stories Ready, the Story with no Check kept in Shaping",
  {
    doc: "epic-proposal.md",
    agentScript: [],
    seed: async (core) => {
      board = await seedEpicProposalBoard(core);
    },
  },
  async ({ page, core, open, shot }) => {
    await open();
    await page.getByRole("button", { name: /^Open FLY-\d+ Parse a file with a bad line and its Rounds$/ }).click();

    const verdict = page.getByRole("heading", {
      level: 2,
      name: /^Autopilot can take \d+ of \d+ Stories on its own\.$/,
    });
    await expect(verdict).toHaveText("Autopilot can take 2 of 3 Stories on its own.");
    const card = page.getByRole("listitem", { name: /^FLY-\d+ stays with you$/ });
    await expect(card).toHaveCount(1);
    await expect(card).toContainText("A parse error reads well");
    await shot("proposal");

    // Send back needs a note; the developer cancels instead.
    await page.getByRole("button", { name: "Send back to Shaping" }).click();
    await expect(page.getByRole("button", { name: "Send back to Shaping" })).toBeDisabled();
    await page.getByRole("button", { name: "Cancel" }).click();

    await card.getByRole("button", { name: "Ask Shaping for a Check" }).click();
    await expect(card).toContainText("Stays in Shaping until Shaping adds a Check");

    await page.getByRole("button", { name: /^Accept: start FLY-\d+ now$/ }).click();
    await expect(verdict).toHaveCount(0);

    const stories = await core.call<StoryRow[]>("story_list", { epicId: board.epicId });
    expect(Object.fromEntries(stories.map((s) => [s.title, s.state]))).toEqual({
      Parser: "ready",
      Reporter: "shaping",
      Writer: "ready",
    });
    expect(await core.call("epic_proposal_get", { epicId: board.epicId })).toBeNull();
    await shot("accepted");
  },
);
