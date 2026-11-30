/**
 * Behaviour under test (#2116): the Epic Proposal view lays the exceptions first (verdict line, a card for
 * each Story that stays with the Developer), then the Story table and the waves. Accept and Send back are
 * its two actions, Send back needs a note, and a card settles its own Story.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { EpicProposalView } from "../EpicProposalView";
import type { EpicProposalDto, ProposalStoryDto } from "../../adapters/tauri";

const epicProposalAccept = vi.fn();
const epicProposalSendBack = vi.fn();
const epicProposalChoose = vi.fn();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    epicProposalAccept: (...args: unknown[]) => epicProposalAccept(...args),
    epicProposalSendBack: (...args: unknown[]) => epicProposalSendBack(...args),
    epicProposalChoose: (...args: unknown[]) => epicProposalChoose(...args),
  };
});

function story(key: string, extra: Partial<ProposalStoryDto> = {}): ProposalStoryDto {
  return {
    id: `id-${key}`,
    key,
    title: `Story ${key}`,
    wave: 1,
    blockedBy: [],
    criteria: [{ id: `c-${key}`, statement: `${key} works.`, hasCheck: true }],
    checks: 1,
    reasons: [],
    choice: null,
    takenBy: "autopilot",
    spend: { lineUsd: null, capUsd: null },
    size: null,
    lane: null,
    ...extra,
  };
}

const clean = story("FLY-2");
const noCheck = story("FLY-3", {
  criteria: [{ id: "c-3", statement: "It feels quick.", hasCheck: false }],
  checks: 0,
  reasons: [{ kind: "noCheck", criteria: ["It feels quick."] }],
  takenBy: "you",
});
const prepareOnly = story("FLY-4", { reasons: [{ kind: "prepareOnly" }], takenBy: "you" });
const dependent = story("FLY-5", {
  wave: 2,
  blockedBy: [{ storyId: noCheck.id, key: "FLY-3", waitsOnOwner: true }],
});

function proposal(extra: Partial<EpicProposalDto> = {}): EpicProposalDto {
  return {
    epicId: "e1",
    projectId: "p1",
    key: "FLY-1",
    title: "Shape an Epic",
    problem: "Shaping is slow.",
    scope: null,
    outOfScope: null,
    exitTest: "It ships.",
    proposedAt: "2026-11-28T00:00:00.000+00:00",
    verdict: { total: 4, autopilot: 2, needYou: 2, withYou: 0, inShaping: 0 },
    exceptions: [prepareOnly, noCheck],
    stories: [clean, noCheck, prepareOnly, dependent],
    waves: [[clean.id, noCheck.id, prepareOnly.id], [dependent.id]],
    assumptions: [],
    firstStartKey: "FLY-2",
    ...extra,
  };
}

function renderView(p: EpicProposalDto = proposal()) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={queryClient}>
      <EpicProposalView projectId="p1" proposal={p} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  epicProposalAccept.mockResolvedValue(undefined);
  epicProposalSendBack.mockResolvedValue(undefined);
  epicProposalChoose.mockResolvedValue(undefined);
});

describe("the Epic Proposal view", () => {
  it("lists each assumption Shaping made, with its answer and reason, before the Stories", () => {
    renderView(
      proposal({
        assumptions: [
          {
            questionId: "q1",
            round: 1,
            number: 1,
            title: "One Story or two",
            question: "Should the feed row and its verb be one Story?",
            answer: "Two Stories",
            because: "each ships alone",
          },
          {
            questionId: "q2",
            round: 1,
            number: 2,
            title: "Order of the Stories",
            question: "Which Story runs first?",
            answer: "The feed row",
            because: "the verb reads it",
          },
        ],
      }),
    );
    const section = screen.getByRole("region", { name: "Assumptions" });
    expect(within(section).getByRole("heading")).toHaveTextContent("2 assumptions Shaping made");
    const items = within(section).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(items[0]).toHaveTextContent("One Story or two");
    expect(items[0]).toHaveTextContent("Assumed: Two Stories");
    expect(items[0]).toHaveTextContent("Because each ships alone");
    expect(section.compareDocumentPosition(screen.getByRole("table")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("shows no assumptions section when Shaping assumed nothing", () => {
    renderView();
    expect(screen.queryByRole("region", { name: "Assumptions" })).toBeNull();
  });

  it("shows each Story's spend line and cap in the table, and says so when a Story has no cap", () => {
    const capped = story("FLY-6", { spend: { lineUsd: 2, capUsd: 8 } });
    const noLine = story("FLY-7", { spend: { lineUsd: null, capUsd: 3.5 } });
    renderView(
      proposal({ stories: [capped, noLine, clean], exceptions: [], waves: [[capped.id, noLine.id, clean.id]] }),
    );

    const rows = within(screen.getByRole("table")).getAllByRole("row");
    expect(screen.getByRole("columnheader", { name: "Spend" })).toBeInTheDocument();
    expect(rows[1]).toHaveTextContent("$2.00 of $8.00 cap");
    expect(rows[2]).toHaveTextContent("No line of $3.50 cap");
    expect(rows[3]).toHaveTextContent("No cap");
  });

  it("shows each Story's size and Risk lane in the table, and says so when it has none", () => {
    const guessed = story("FLY-8", { size: "S", lane: { lane: "contained", source: "shaping" } });
    const read = story("FLY-9", { size: "M", lane: { lane: "wide", source: "landing" } });
    renderView(proposal({ stories: [guessed, read, clean], exceptions: [], waves: [[guessed.id, read.id, clean.id]] }));

    const rows = within(screen.getByRole("table")).getAllByRole("row");
    expect(screen.getByRole("columnheader", { name: "Size" })).toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: "Lane" })).toBeInTheDocument();
    expect(rows[1]).toHaveTextContent("S");
    expect(rows[1]).toHaveTextContent("Contained · guessed");
    expect(rows[2]).toHaveTextContent("Wide · read from the diff");
    expect(rows[3]).toHaveTextContent("No size");
    expect(rows[3]).toHaveTextContent("No lane yet");
  });

  it("leads with the verdict, then a card per exception, then the Stories and the waves", () => {
    renderView();
    const verdict = screen.getByRole("heading", { level: 2 });
    expect(verdict).toHaveTextContent("Autopilot can take 2 of 4 Stories on its own.");
    expect(screen.getByText("2 need you first.")).toBeInTheDocument();

    const cards = within(screen.getByRole("list", { name: "Stories that stay with you" })).getAllByRole("listitem");
    expect(cards.map((c) => c.getAttribute("aria-label"))).toEqual(["FLY-4 stays with you", "FLY-3 stays with you"]);
    expect(within(cards[0]!).getByText(/Prepare-only/)).toBeInTheDocument();
    expect(within(cards[1]!).getByText("“It feels quick.”")).toBeInTheDocument();

    const order = [verdict, cards[0]!, screen.getByRole("table"), screen.getByRole("list", { name: "Waves" })];
    for (let i = 1; i < order.length; i++) {
      expect(order[i - 1]!.compareDocumentPosition(order[i]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    expect(screen.getByText("Wave 1")).toBeInTheDocument();
    expect(screen.getByText("Wave 2")).toBeInTheDocument();
  });

  it("draws an edge that waits on a Story with the Developer as dashed, and a missing Check red", () => {
    const { container } = renderView();
    const edge = container.querySelector("[data-edge='waits-on-owner']");
    expect(edge).toHaveTextContent("waits for your merge of FLY-3");
    expect(edge?.className).toContain("border-dashed");
    const row = screen.getByText("Story FLY-3", { selector: "span" }).closest("tr")!;
    expect(within(row).getByText("0/1").className).toContain("text-destructive-text");
    fireEvent.click(within(row).getByRole("button"));
    expect(screen.getByText(/No Check: cannot run on Autopilot/)).toBeInTheDocument();
  });

  it("names the Story Accept starts and accepts the Epic", async () => {
    renderView();
    fireEvent.click(screen.getByRole("button", { name: "Accept: start FLY-2 now" }));
    await waitFor(() => expect(epicProposalAccept).toHaveBeenCalledWith("e1"));
  });

  it("sends back to Shaping only with a note", async () => {
    renderView();
    fireEvent.click(screen.getByRole("button", { name: "Send back to Shaping" }));
    const send = screen.getByRole("button", { name: "Send back to Shaping" });
    expect(send).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Note to Shaping"), { target: { value: "  " } });
    expect(send).toBeDisabled();
    fireEvent.change(screen.getByLabelText("Note to Shaping"), { target: { value: "Split FLY-3." } });
    expect(send).toBeEnabled();
    fireEvent.click(send);
    await waitFor(() => expect(epicProposalSendBack).toHaveBeenCalledWith("e1", "Split FLY-3."));
    expect(epicProposalAccept).not.toHaveBeenCalled();
  });

  it("settles one card on its own, with the choices its reason allows", async () => {
    renderView();
    const prepare = screen.getByRole("listitem", { name: "FLY-4 stays with you" });
    expect(within(prepare).queryByRole("button", { name: "Ask Shaping for a Check" })).toBeNull();
    fireEvent.click(within(prepare).getByRole("button", { name: "I run it" }));
    await waitFor(() => expect(epicProposalChoose).toHaveBeenCalledWith("id-FLY-4", "owner"));

    const unchecked = screen.getByRole("listitem", { name: "FLY-3 stays with you" });
    fireEvent.click(within(unchecked).getByRole("button", { name: "Ask Shaping for a Check" }));
    await waitFor(() => expect(epicProposalChoose).toHaveBeenCalledWith("id-FLY-3", "shaping"));
    expect(epicProposalAccept).not.toHaveBeenCalled();
  });

  it("shows a settled card with Undo, and shows a refusal from the core", async () => {
    epicProposalAccept.mockRejectedValue(new Error("authority refused"));
    renderView(proposal({ exceptions: [{ ...noCheck, choice: "shaping" }, prepareOnly] }));
    const card = screen.getByRole("listitem", { name: "FLY-3 stays with you" });
    expect(within(card).getByText(/Stays in Shaping/)).toBeInTheDocument();
    fireEvent.click(within(card).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(epicProposalChoose).toHaveBeenCalledWith("id-FLY-3", null));
    fireEvent.click(screen.getByRole("button", { name: /^Accept/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("authority refused");
  });
});
