/**
 * Withdrawing Autopilot from an Epic (#2116) as a flow. An Epic holds a live grant, so its row says "Autopilot on"
 * and the Autopilot band heads the board. The developer opens Withdraw, reads what running work does, keeps
 * Autopilot on once, then withdraws. The grant is gone, the row and the band lose "Autopilot on", and the Stories
 * stay as they were. The doc is `docs/flows/autopilot-withdraw.md`.
 */
import { expect } from "@playwright/test";
import { flow } from "../fixtures";
import { seedAutopilotEpicBoard, type Board } from "../seed";

let board: Board & { stories: { id: string; key?: string }[] };

interface BandRead {
  paused: boolean;
  epics: { epicId: string }[];
}

interface StoryRow {
  title: string;
  state: string;
}

flow(
  "Autopilot is withdrawn from an Epic: the grant ends, the Stories stay Ready",
  {
    doc: "autopilot-withdraw.md",
    agentScript: [],
    seed: async (core) => {
      board = await seedAutopilotEpicBoard(core);
    },
  },
  async ({ page, core, open, shot }) => {
    await open();

    // The strip's Autopilot block is a region of the same name on every screen, so the band is found by its marker.
    const band = page.locator("section[data-autopilot-band]");
    await expect(band.getByRole("heading", { level: 2, name: "Autopilot", exact: true })).toBeVisible();
    const onBadge = page.locator('[data-slot="epic-autopilot"]').getByText("Autopilot on", { exact: true });
    await expect(onBadge).toHaveCount(1);
    await shot("autopilot-on");

    const withdraw = page.getByRole("button", {
      name: /^Withdraw Autopilot from FLY-\d+ Parse a file with a bad line$/,
    });
    await withdraw.click();
    const dialog = page.getByRole("alertdialog", { name: "Withdraw Autopilot from Parse a file with a bad line?" });
    await expect(dialog).toContainText("A running session finishes its Story");

    // Keeping Autopilot on changes nothing.
    await dialog.getByRole("button", { name: "Keep Autopilot on" }).click();
    await expect(dialog).toHaveCount(0);
    expect((await core.call<BandRead>("autopilot_band", { projectId: board.projectId })).epics).toHaveLength(1);

    await withdraw.click();
    await dialog.getByRole("button", { name: "Withdraw Autopilot", exact: true }).click();
    await expect(onBadge).toHaveCount(0);
    await expect(band).toHaveCount(0);

    const read = await core.call<BandRead>("autopilot_band", { projectId: board.projectId });
    expect(read.epics).toEqual([]);
    const stories = await core.call<StoryRow[]>("story_list", { epicId: board.epicId });
    expect(Object.fromEntries(stories.map((s) => [s.title, s.state]))).toEqual({
      Parser: "ready",
      Reporter: "shaping",
      Writer: "ready",
    });
    await shot("withdrawn");
  },
);
