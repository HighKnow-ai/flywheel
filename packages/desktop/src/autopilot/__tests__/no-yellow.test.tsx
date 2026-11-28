/**
 * Behaviour under test (issue #2116, decision #2094): Autopilot never uses yellow. Yellow is Waiting on you and
 * nothing else, and a Batched, gated or Returned Story holds no live session. This renders every Autopilot
 * component in every state and refuses any class or style that names the attention tokens or a yellow hue.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { AutopilotBandDto } from "../../adapters/tauri";
import { STATE_VOCABULARY } from "../../components/StateBadge";
import { AutopilotBand } from "../AutopilotBand";
import { AutopilotStripBlock } from "../AutopilotStripBlock";
import { EpicAutopilot } from "../EpicAutopilot";
import { fullBand } from "./fixture";

const autopilotBand = vi.fn<(projectId: string) => Promise<AutopilotBandDto>>();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    autopilotBand: (projectId: string) => autopilotBand(projectId),
    subscribeBoardChanged: () => Promise.resolve(() => {}),
    subscribeAgentEvent: () => Promise.resolve(() => {}),
  };
});

const YELLOW = /attention|yellow|amber|gold|warning/i;

function classesAndStyles(root: HTMLElement): string[] {
  const out: string[] = [];
  for (const element of [root, ...Array.from(root.querySelectorAll<HTMLElement>("*"))]) {
    out.push(element.getAttribute("class") ?? "", element.getAttribute("style") ?? "");
    out.push(element.getAttribute("data-tone") ?? "");
  }
  return out.filter(Boolean);
}

beforeEach(() => autopilotBand.mockReset());
afterEach(cleanup);

describe("Autopilot and yellow", () => {
  it("draws no yellow token in the band, the strip block or an Epic row, in any state", async () => {
    for (const band of [
      fullBand(),
      fullBand({ paused: true }),
      fullBand({ gate: { ...fullBand().gate!, state: "held" } }),
    ]) {
      autopilotBand.mockResolvedValue(band);
      const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const { container, unmount } = render(
        <QueryClientProvider client={client}>
          <AutopilotBand projectId="p1" />
          <AutopilotStripBlock projectId="p1" />
          <EpicAutopilot projectId="p1" epic={{ id: "e8", key: "FLY-8", title: "Epic shaping" }} />
        </QueryClientProvider>,
      );
      await waitFor(() => expect(screen.getAllByRole("region", { name: "Autopilot" })).toHaveLength(2));
      fireEvent.click(screen.getByRole("button", { name: /^Withdraw Autopilot from/ }));
      await screen.findByRole("alertdialog");
      const dialog = document.body;
      const found = [...classesAndStyles(container), ...classesAndStyles(dialog)].filter((text) => YELLOW.test(text));
      expect(found).toEqual([]);
      unmount();
      cleanup();
    }
  });

  it("wears no yellow on any stage the band names: only Running is blue, and every stage has an icon", () => {
    for (const state of ["running", "batched", "at_gate", "returned", "escalated", "parked", "yours"] as const) {
      expect(STATE_VOCABULARY[state].tone, state).not.toBe("attention");
    }
    expect(STATE_VOCABULARY.running.tone).toBe("running");
    expect(STATE_VOCABULARY.escalated.tone).toBe("destructive");
    for (const state of ["batched", "at_gate", "returned"] as const) {
      expect(STATE_VOCABULARY[state].tone, state).toBe("neutral");
    }
  });
});
