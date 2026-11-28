/**
 * Behaviour under test (issue #2116, decision #2094): an Epic row says "Autopilot on" while its grant is live,
 * and Withdraw asks first, then calls `epic_autopilot_withdraw` and says the result.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { AutopilotBandDto } from "../../adapters/tauri";
import { EpicAutopilot } from "../EpicAutopilot";
import { fullBand } from "./fixture";

const autopilotBand = vi.fn<(projectId: string) => Promise<AutopilotBandDto>>();
const epicAutopilotWithdraw = vi.fn<(epicId: string) => Promise<void>>();
const notifySuccess = vi.fn();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    autopilotBand: (projectId: string) => autopilotBand(projectId),
    epicAutopilotWithdraw: (epicId: string) => epicAutopilotWithdraw(epicId),
    subscribeBoardChanged: () => Promise.resolve(() => {}),
    subscribeAgentEvent: () => Promise.resolve(() => {}),
  };
});

vi.mock("@/lib/notify", () => ({
  notify: { success: (...args: unknown[]) => notifySuccess(...args), error: () => {}, dismiss: () => {} },
}));

const EPIC = { id: "e8", key: "FLY-8", title: "Epic shaping" };

function renderRow(epic = EPIC) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <EpicAutopilot projectId="p1" epic={epic} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  autopilotBand.mockReset().mockResolvedValue(fullBand());
  epicAutopilotWithdraw.mockReset().mockResolvedValue();
  notifySuccess.mockReset();
});

afterEach(cleanup);

describe("an Epic row under Autopilot", () => {
  it("says Autopilot on while the Epic's grant is live", async () => {
    renderRow();
    expect(await screen.findByText("Autopilot on")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Withdraw Autopilot from FLY-8 Epic shaping" })).toBeInTheDocument();
  });

  it("draws nothing for an Epic with no live grant", async () => {
    const { container } = renderRow({ id: "e10", key: "FLY-10", title: "Milestone shaping" });
    await waitFor(() => expect(autopilotBand).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("asks before it withdraws, and says what running work does", async () => {
    renderRow();
    fireEvent.click(await screen.findByRole("button", { name: /^Withdraw Autopilot from FLY-8/ }));
    const dialog = await screen.findByRole("alertdialog", { name: "Withdraw Autopilot from Epic shaping?" });
    expect(within(dialog).getByText(/A running session finishes its Story/)).toBeInTheDocument();
    expect(epicAutopilotWithdraw).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Keep Autopilot on" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    expect(epicAutopilotWithdraw).not.toHaveBeenCalled();
  });

  it("Withdraw calls its command for the Epic and says the result", async () => {
    renderRow();
    fireEvent.click(await screen.findByRole("button", { name: /^Withdraw Autopilot from FLY-8/ }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Withdraw Autopilot" }));

    await waitFor(() => expect(epicAutopilotWithdraw).toHaveBeenCalledWith("e8"));
    await waitFor(() =>
      expect(notifySuccess).toHaveBeenCalledWith(
        "Autopilot withdrawn from FLY-8",
        expect.objectContaining({ description: expect.stringContaining("Nothing new starts") }),
      ),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
  });

  it("a refused Withdraw keeps the dialog open and says why", async () => {
    epicAutopilotWithdraw.mockRejectedValue(new Error("no live grant on this Epic"));
    renderRow();
    fireEvent.click(await screen.findByRole("button", { name: /^Withdraw Autopilot from FLY-8/ }));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Withdraw Autopilot" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("no live grant on this Epic");
    expect(notifySuccess).not.toHaveBeenCalled();
  });
});
