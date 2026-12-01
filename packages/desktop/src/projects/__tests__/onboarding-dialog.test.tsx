import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { OnboardingDialog } from "../OnboardingDialog";
import type { Project } from "../../board/useBoardQuery";
import type { OnboardingReportDto } from "../../adapters/tauri";

const reportMock = vi.fn();
const acceptMock = vi.fn();
vi.mock("../../adapters/tauri", () => ({
  onboardingReport: (...args: unknown[]) => reportMock(...args),
  onboardingAccept: (...args: unknown[]) => acceptMock(...args),
}));

const project = { id: "p1", name: "HighKnow", keyPrefix: "HK" } as unknown as Project;

const report: OnboardingReportDto = {
  adapter: {
    state: "found",
    refused: null,
    note: null,
    pending: true,
    selfTest: [
      { name: "entry `hk adapter`", ok: true, detail: "printed JSON" },
      { name: "lane `hk adapter lane`", ok: false, detail: "ended with exit status 2" },
    ],
  },
  branch: { defaultBranch: "main", note: null, pending: false },
  sandbox: {
    rows: [
      {
        session: "Story",
        mode: "unattended",
        tool: "parks the Story",
        question: "parks the Story",
        gated: "parks the Story",
      },
    ],
    standingRules: 2,
  },
  conventions: {
    lines: [{ title: "criterion ↔ Check", enabled: true, pending: true }],
    adrFolder: "docs/decisions",
    exemptAdrs: 3,
  },
  hooks: {
    manager: "lefthook",
    location: "lefthook.yml",
    hooksDir: "/x",
    storyTitle: "Wire hooks",
    wired: null,
    note: null,
    pending: true,
  },
  folderNote: null,
  work: [
    { key: "HK-1", title: "Fine", lane: "contained", takeable: true, refusals: [] },
    { key: "HK-2", title: "Vague", lane: "wide", takeable: false, refusals: ["It has no criterion."] },
  ],
  adoption: [{ number: 7, title: "Fix the tooltip", becomes: "an Intake Proposal", skipped: false }],
  issuesNote: null,
  digest: "abc123",
  nothingNew: false,
};

function renderDialog(onClose = vi.fn()) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <OnboardingDialog project={project} onClose={onClose} />
    </QueryClientProvider>,
  );
  return onClose;
}

describe("OnboardingDialog (issue #2119, decision #2092)", () => {
  beforeEach(() => {
    reportMock.mockResolvedValue(report);
    acceptMock.mockResolvedValue({ summary: "stored the Conventions" });
  });
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("shows each section of the dry-run report", async () => {
    renderDialog();
    const dialog = await screen.findByRole("dialog");
    for (const name of [
      "Adapter",
      "Sandbox policy",
      "Conventions",
      "Hooks",
      "Shape check and Risk lanes",
      "Open issues",
    ]) {
      expect(await within(dialog).findByRole("region", { name })).toBeInTheDocument();
    }
    expect(within(dialog).getByText(/Failed: lane `hk adapter lane`/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Autopilot could take 1 of 2 Stories/)).toBeInTheDocument();
    expect(within(dialog).getByText(/HK-2 Vague \(wide\) would be refused: It has no criterion\./)).toBeInTheDocument();
    expect(within(dialog).getByText("#7 Fix the tooltip: an Intake Proposal")).toBeInTheDocument();
    expect(reportMock).toHaveBeenCalledWith("p1");
  });

  it("shows the note of a project with no adapter file", async () => {
    reportMock.mockResolvedValue({
      ...report,
      adapter: {
        ...report.adapter,
        state: "absent",
        selfTest: [],
        note: "Without an adapter the project lands by pull request through the forge.",
      },
    });
    renderDialog();
    expect(await screen.findByText(/lands by pull request through the forge/)).toBeInTheDocument();
  });

  it("shows why the default branch was not read", async () => {
    reportMock.mockResolvedValue({
      ...report,
      branch: { defaultBranch: null, note: "The default branch was not read from origin: no remote.", pending: false },
    });
    renderDialog();
    expect(await screen.findByText(/was not read from origin: no remote/)).toBeInTheDocument();
  });

  it("says how Flywheel's hooks run and asks for no hook Story", async () => {
    reportMock.mockResolvedValue({
      ...report,
      hooks: { ...report.hooks, pending: false, wired: "Flywheel's hooks run through core.hooksPath (/x)." },
    });
    renderDialog();
    expect(await screen.findByText(/hooks run through core\.hooksPath/)).toBeInTheDocument();
    expect(screen.queryByText(/would be created/)).not.toBeInTheDocument();
    expect(screen.queryByText(/already on the board/)).not.toBeInTheDocument();
  });

  it("shows why plain git hooks are not installed", async () => {
    reportMock.mockResolvedValue({
      ...report,
      hooks: {
        ...report.hooks,
        manager: "plain git hooks",
        pending: false,
        note: "Flywheel's hooks are not installed: a pre-push hook already exists. Wire them by hand.",
      },
    });
    renderDialog();
    expect(await screen.findByText(/hooks are not installed: a pre-push hook already exists/)).toBeInTheDocument();
    expect(screen.queryByText(/would be created/)).not.toBeInTheDocument();
  });

  it("shows the folder note of a project inside a larger repository", async () => {
    reportMock.mockResolvedValue({
      ...report,
      folderNote: "This project is the folder `flywheel` of the repository at `/r`.",
    });
    renderDialog();
    expect(await screen.findByText(/is the folder `flywheel` of the repository at `\/r`/)).toBeInTheDocument();
  });

  it("sends Accept with the digest of the report shown, once, and closes", async () => {
    const onClose = renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Accept" }));
    await waitFor(() => expect(acceptMock).toHaveBeenCalledWith("p1", "abc123"));
    expect(acceptMock).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it("closes on Cancel and applies nothing", async () => {
    const onClose = renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalled();
    expect(acceptMock).not.toHaveBeenCalled();
  });

  it("shows the core's refusal and keeps the dialog open", async () => {
    acceptMock.mockRejectedValue("The project changed since the report was made.");
    const onClose = renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Accept" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("changed since the report");
    expect(onClose).not.toHaveBeenCalled();
  });
});
