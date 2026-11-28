/**
 * Behaviour under test (issue #2116, decision #2094): the Autopilot band draws each state of the core's
 * `autopilot_band` read as given, Pause and Resume call their commands and say the result, and Autopilot never
 * wears yellow.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { AutopilotBandDto } from "../../adapters/tauri";
import { AutopilotBand } from "../AutopilotBand";
import { fullBand, IDLE_BAND } from "./fixture";

const autopilotBand = vi.fn<(projectId: string) => Promise<AutopilotBandDto>>();
const projectAutopilotPause = vi.fn<(projectId: string) => Promise<void>>();
const projectAutopilotResume = vi.fn<(projectId: string) => Promise<void>>();
const notifySuccess = vi.fn();
const notifyError = vi.fn();
const boardChanged: (() => void)[] = [];

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    autopilotBand: (projectId: string) => autopilotBand(projectId),
    projectAutopilotPause: (projectId: string) => projectAutopilotPause(projectId),
    projectAutopilotResume: (projectId: string) => projectAutopilotResume(projectId),
    subscribeBoardChanged: (handler: () => void) => {
      boardChanged.push(handler);
      return Promise.resolve(() => {});
    },
    subscribeAgentEvent: () => Promise.resolve(() => {}),
  };
});

vi.mock("@/lib/notify", () => ({
  notify: {
    success: (...args: unknown[]) => notifySuccess(...args),
    error: (...args: unknown[]) => notifyError(...args),
    dismiss: () => {},
  },
}));

function renderBand() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <AutopilotBand projectId="p1" projectName="Threadfin" />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.useRealTimers();
  vi.setSystemTime(new Date("2026-11-28T10:00:00.000+00:00"));
  autopilotBand.mockReset();
  projectAutopilotPause.mockReset().mockResolvedValue();
  projectAutopilotResume.mockReset().mockResolvedValue();
  notifySuccess.mockReset();
  notifyError.mockReset();
  boardChanged.length = 0;
});

afterEach(cleanup);

describe("the Autopilot band", () => {
  it("draws Running, the forming Batch, the Batch at the gate and Returned from the read", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true, now: new Date("2026-11-28T10:00:00.000+00:00") });
    autopilotBand.mockResolvedValue(fullBand());
    renderBand();

    const band = await screen.findByRole("region", { name: "Autopilot" });
    expect(within(band).getByText("on for FLY-8, FLY-9")).toBeInTheDocument();
    expect(within(band).getByText("2 of 4 sessions")).toBeInTheDocument();
    expect(within(band).getByText("Landed today: 7 Stories in 2 Batches")).toBeInTheDocument();

    const running = within(band).getByRole("list", { name: "Running unattended" });
    expect(within(running).getAllByRole("listitem")).toHaveLength(2);
    expect(within(running).getByText("Write round-dock.test.tsx")).toBeInTheDocument();
    expect(within(running).getByText("Running for 4 min")).toBeInTheDocument();

    expect(within(band).getByText("2 of 4 Stories · closes in 4 min")).toBeInTheDocument();
    const forming = within(band).getByRole("list", { name: "Batch forming" });
    expect(within(forming).getByText("A spec change is decided in place")).toBeInTheDocument();

    const gate = within(band).getByRole("list", { name: "Batch at the Merge gate" });
    expect(within(gate).getAllByRole("listitem")).toHaveLength(2);
    expect(within(band).getByRole("progressbar", { name: "Merge gate progress" })).toHaveAttribute(
      "aria-valuenow",
      "60",
    );
    expect(within(band).getByText("12 of ~20 min")).toBeInTheDocument();

    const returned = within(band).getByRole("list", { name: "Returned Stories" });
    expect(within(returned).getByText("Correction 2 of 3 · e2e flow failed in the gate")).toBeInTheDocument();
  });

  it("reads the band again when the board changes", async () => {
    autopilotBand.mockResolvedValue(fullBand());
    renderBand();
    await screen.findByRole("region", { name: "Autopilot" });
    await waitFor(() => expect(boardChanged.length).toBeGreaterThan(0));
    expect(autopilotBand).toHaveBeenCalledTimes(1);

    autopilotBand.mockResolvedValue(fullBand({ running: [] }));
    boardChanged.forEach((handler) => handler());
    expect(await screen.findByText("0 of 4 sessions")).toBeInTheDocument();
    expect(autopilotBand).toHaveBeenCalledTimes(2);
  });

  it("leaves out each row that has nothing in it", async () => {
    autopilotBand.mockResolvedValue(fullBand({ running: [], forming: null, gate: null, returned: [] }));
    renderBand();
    const band = await screen.findByRole("region", { name: "Autopilot" });
    expect(band.querySelectorAll("[data-band-row]")).toHaveLength(0);
    expect(within(band).getByText("0 of 4 sessions")).toBeInTheDocument();
  });

  it("draws no band for a project Autopilot has never touched", async () => {
    autopilotBand.mockResolvedValue(IDLE_BAND);
    renderBand();
    await waitFor(() => expect(autopilotBand).toHaveBeenCalledWith("p1"));
    expect(screen.queryByRole("region", { name: "Autopilot" })).not.toBeInTheDocument();
  });

  it("Pause calls its command for the project and says what it did", async () => {
    autopilotBand.mockResolvedValue(fullBand());
    renderBand();
    fireEvent.click(await screen.findByRole("button", { name: "Pause Autopilot" }));
    await waitFor(() => expect(projectAutopilotPause).toHaveBeenCalledWith("p1"));
    expect(projectAutopilotResume).not.toHaveBeenCalled();
    await waitFor(() => expect(notifySuccess).toHaveBeenCalledWith("Autopilot paused in Threadfin", expect.anything()));
  });

  it("a paused project says so and Resume calls its command", async () => {
    autopilotBand.mockResolvedValue(fullBand({ paused: true }));
    renderBand();
    expect(await screen.findByText("Paused")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pause Autopilot" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Resume Autopilot" }));
    await waitFor(() => expect(projectAutopilotResume).toHaveBeenCalledWith("p1"));
    await waitFor(() => expect(notifySuccess).toHaveBeenCalledWith("Autopilot resumed in Threadfin"));
  });

  it("a refused Pause says why and keeps the control", async () => {
    autopilotBand.mockResolvedValue(fullBand());
    projectAutopilotPause.mockRejectedValue(new Error("the board is locked"));
    renderBand();
    fireEvent.click(await screen.findByRole("button", { name: "Pause Autopilot" }));
    await waitFor(() =>
      expect(notifyError).toHaveBeenCalledWith("Couldn't pause Autopilot", { description: "the board is locked" }),
    );
    expect(screen.getByRole("button", { name: "Pause Autopilot" })).toBeInTheDocument();
  });
});
