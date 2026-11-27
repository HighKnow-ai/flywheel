/**
 * Behaviour under test (issue #2118): an issue opened on GitHub shows in the triage drawer under "From GitHub", its
 * card naming the author and the issue number instead of a filing Story. Accepting it names the Epic, and for an
 * outside author asks for the description in the developer's own words; the issue's text is never the Story's.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ProposalDrawer } from "../ProposalDrawer";
import { useTriageDrawer } from "../triageStore";
import { resetUiState } from "../../state/uiStore";
import type { TriageProposalDto } from "../../adapters/tauri";

const proposalAmend = vi.fn();
const proposalReject = vi.fn();
const proposalAccept = vi.fn();

vi.mock("@/lib/notify", () => ({ notify: { success: vi.fn(), error: vi.fn(), dismiss: vi.fn() } }));
vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    proposalListForTriage: () => Promise.resolve([intakeCard(true)]),
    milestoneList: () => Promise.resolve([{ id: "m1" }]),
    epicList: () =>
      Promise.resolve([
        { id: "e1", key: "FLY-1", title: "Parser", state: "ready" },
        { id: "e2", key: "FLY-2", title: "Old", state: "done" },
      ]),
    proposalAmend: (...args: unknown[]) => proposalAmend(...args),
    proposalReject: (...args: unknown[]) => proposalReject(...args),
    proposalAccept: (...args: unknown[]) => proposalAccept(...args),
    subscribeBoardChanged: () => Promise.resolve(() => {}),
    subscribeAgentEvent: () => Promise.resolve(() => {}),
  };
});

function intakeCard(outside: boolean): TriageProposalDto {
  return {
    proposal: {
      id: "p-gh",
      projectId: "p1",
      sessionId: null,
      epicId: null,
      verb: "create",
      targetType: "story",
      targetId: null,
      payload: {
        source: "github",
        title: "GitHub issue #42",
        description: "",
        intake: {
          number: 42,
          author: "stranger",
          url: "https://github.com/acme/app/issues/42",
          outside,
          issue_title: "Add dark mode",
          note: { epic: null, kind: null, criterion: null, risk_lane: null },
        },
      },
      rationale: null,
      state: "pending",
      createdAt: "2026-11-27T08:00:00Z",
      rejectionReason: null,
      stageId: null,
      roundId: null,
    },
    storyId: "p-gh",
    storyKey: "",
    storyTitle: "",
    epicKey: null,
    epicTitle: null,
    milestoneTitle: null,
    targetKey: null,
    targetTitle: null,
    reorder: null,
  };
}

beforeEach(() => {
  resetUiState();
  proposalAmend.mockReset().mockResolvedValue(undefined);
  proposalReject.mockReset().mockResolvedValue(undefined);
  proposalAccept.mockReset().mockResolvedValue(undefined);
  useTriageDrawer.getState().openTriage("p1", null);
});

afterEach(() => {
  cleanup();
  useTriageDrawer.getState().closeTriage();
});

function renderDrawer() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <ProposalDrawer projectId="p1" />
    </QueryClientProvider>,
  );
}

describe("Intake Proposals in the triage drawer", () => {
  it("groups the issue under From GitHub and names its author and number, not a filing Story", async () => {
    renderDrawer();
    const drawer = await screen.findByRole("dialog", { name: /Triage Proposals/ });
    await within(drawer).findByText("Add dark mode");
    expect(within(drawer).getByRole("heading", { name: /From GitHub/ })).toBeInTheDocument();
    const card = within(drawer).getByText("Add dark mode").closest("[data-proposal-card]") as HTMLElement;
    expect(within(card).getByText("stranger")).toBeInTheDocument();
    expect(within(card).getByText("#42")).toBeInTheDocument();
    expect(within(card).queryByText("Filed by")).toBeNull();
    expect(within(card).queryByText("GitHub issue #42")).toBeNull();
  });

  it("Accept opens the edit; an outside issue needs an Epic and the developer's description", async () => {
    renderDrawer();
    const drawer = await screen.findByRole("dialog", { name: /Triage Proposals/ });
    await within(drawer).findByText("Add dark mode");
    fireEvent.click(within(drawer).getByRole("button", { name: /^Accept New Story/ }));
    expect(proposalAccept).not.toHaveBeenCalled();
    expect(within(drawer).queryByRole("button", { name: /^Amend/ })).toBeNull();

    const accept = () => within(drawer).getByRole("button", { name: /^Accept edit/ });
    expect(accept()).toBeDisabled();
    await waitFor(() => expect(within(drawer).getByRole("option", { name: "FLY-1 Parser" })).toBeInTheDocument());
    expect(within(drawer).queryByRole("option", { name: "FLY-2 Old" })).toBeNull();
    fireEvent.change(within(drawer).getByLabelText("Epic"), { target: { value: "e1" } });
    expect(accept()).toBeDisabled();
    fireEvent.change(within(drawer).getByLabelText("Description, in your words"), {
      target: { value: "Offer a dark colour scheme." },
    });
    fireEvent.click(accept());

    await waitFor(() =>
      expect(proposalAmend).toHaveBeenCalledWith(
        "p-gh",
        expect.objectContaining({
          epic_id: "e1",
          title: "Add dark mode",
          description: "Offer a dark colour scheme.",
        }),
      ),
    );
  });
});
