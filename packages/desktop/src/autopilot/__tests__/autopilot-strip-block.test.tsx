/**
 * Behaviour under test (issue #2116, decision #2094): the strip's Autopilot block shows the session dots against
 * the cap, the Batch at the gate with its progress, and Pause or Resume for the project.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { AutopilotBandDto } from "../../adapters/tauri";
import { AutopilotStripBlock } from "../AutopilotStripBlock";
import { fullBand, IDLE_BAND } from "./fixture";

const autopilotBand = vi.fn<(projectId: string) => Promise<AutopilotBandDto>>();
const projectAutopilotPause = vi.fn<(projectId: string) => Promise<void>>();
const projectAutopilotResume = vi.fn<(projectId: string) => Promise<void>>();
const notifySuccess = vi.fn();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    autopilotBand: (projectId: string) => autopilotBand(projectId),
    projectAutopilotPause: (projectId: string) => projectAutopilotPause(projectId),
    projectAutopilotResume: (projectId: string) => projectAutopilotResume(projectId),
    subscribeBoardChanged: () => Promise.resolve(() => {}),
    subscribeAgentEvent: () => Promise.resolve(() => {}),
  };
});

vi.mock("@/lib/notify", () => ({
  notify: { success: (...args: unknown[]) => notifySuccess(...args), error: () => {}, dismiss: () => {} },
}));

function renderBlock() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <AutopilotStripBlock projectId="p1" projectName="Threadfin" />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  autopilotBand.mockReset();
  projectAutopilotPause.mockReset().mockResolvedValue();
  projectAutopilotResume.mockReset().mockResolvedValue();
  notifySuccess.mockReset();
});

afterEach(cleanup);

describe("the strip's Autopilot block", () => {
  it("shows the sessions against the cap and the Batch at the gate with its progress", async () => {
    autopilotBand.mockResolvedValue(fullBand());
    renderBlock();
    const block = await screen.findByRole("region", { name: "Autopilot" });
    expect(within(block).getByLabelText("2 of 4 sessions")).toHaveTextContent("2/4");
    expect(within(block).getByText("Batch at the gate")).toBeInTheDocument();
    expect(within(block).getByRole("progressbar", { name: "Merge gate progress" })).toBeInTheDocument();
  });

  it("says when no Batch waits at the gate", async () => {
    autopilotBand.mockResolvedValue(fullBand({ gate: null }));
    renderBlock();
    expect(await screen.findByText("No Batch at the gate")).toBeInTheDocument();
  });

  it("Pause calls its command and Resume replaces it while the project is paused", async () => {
    autopilotBand.mockResolvedValue(fullBand());
    renderBlock();
    fireEvent.click(await screen.findByRole("button", { name: "Pause" }));
    await waitFor(() => expect(projectAutopilotPause).toHaveBeenCalledWith("p1"));
    await waitFor(() => expect(notifySuccess).toHaveBeenCalledWith("Autopilot paused in Threadfin", expect.anything()));

    cleanup();
    autopilotBand.mockResolvedValue(fullBand({ paused: true }));
    renderBlock();
    expect(await screen.findByText("Paused")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(projectAutopilotResume).toHaveBeenCalledWith("p1"));
  });

  it("draws nothing for a project Autopilot has never touched", async () => {
    autopilotBand.mockResolvedValue(IDLE_BAND);
    const { container } = renderBlock();
    await waitFor(() => expect(autopilotBand).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });
});
