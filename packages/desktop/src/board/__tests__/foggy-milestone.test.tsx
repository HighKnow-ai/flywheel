/**
 * Behaviour under test (decision #2102, Autopilot story 5): a foggy idea is a Milestone in Shaping, and
 * its research questions are Quick Stories in its "Research questions" Epic. The board draws the
 * Milestone's state, the research Epic marked "Research", and each question as a Story row.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { StoryBoard } from "../StoryBoard";
import { resetUiState, useUiStore } from "../../state/uiStore";
import type { EpicDto, EpicProgressDto, MilestoneDto, RosterRowDto, StoryDto } from "../../adapters/tauri";

const milestoneList = vi.fn();
const milestoneProgress = vi.fn();
const epicList = vi.fn();
const storyListForProject = vi.fn();
const rosterRows = vi.fn();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    needsYouList: () => Promise.resolve([]),
    subscribeAgentEvent: () => Promise.resolve(() => {}),
    subscribeBoardChanged: () => Promise.resolve(() => {}),
    milestoneList: (...args: unknown[]) => milestoneList(...args),
    milestoneProgress: (...args: unknown[]) => milestoneProgress(...args),
    epicList: (...args: unknown[]) => epicList(...args),
    storyListForProject: (...args: unknown[]) => storyListForProject(...args),
    rosterRows: (...args: unknown[]) => rosterRows(...args),
    proposalListForTriage: () => Promise.resolve([]),
    taskList: () => Promise.resolve([]),
    storyStopped: () => Promise.resolve(null),
    sessionsForStory: () => Promise.resolve([]),
  };
});

const milestone: MilestoneDto = {
  id: "m1",
  projectId: "p1",
  title: "Offline mode",
  exitTest: "A developer works a day with no network",
  state: "shaping",
  current: true,
  rank: "a",
};

const researchEpic: EpicDto = {
  id: "e1",
  projectId: "p1",
  milestoneId: "m1",
  key: "FLY-1",
  title: "Research questions",
  problem: null,
  scope: null,
  outOfScope: null,
  exitTest: null,
  state: "shaping",
  rank: "a",
};

function question(id: string, key: string, title: string, state: string): StoryDto {
  return {
    id,
    projectId: "p1",
    epicId: "e1",
    key,
    title,
    description: title,
    state,
    runsAfterStoryId: null,
    rank: "a",
  };
}

function figures(storyId: string): RosterRowDto {
  return {
    storyId,
    attention: null,
    endingReason: null,
    liveSessionId: null,
    doingTaskTitle: null,
    criteriaMet: 0,
    criteriaTotal: 1,
    tasksDone: 0,
    tasksTotal: 0,
    review: null,
    canMakeReady: false,
  };
}

beforeEach(() => {
  resetUiState();
  useUiStore.setState({ currentProjectId: "p1" });
  const counts = {
    shaping: 0,
    ready: 1,
    running: 0,
    waitingOnYou: 0,
    stopped: 0,
    inReview: 1,
    merged: 0,
    dropped: 0,
    storiesTotal: 2,
  };
  const epic: EpicProgressDto = {
    epicId: "e1",
    key: "FLY-1",
    title: "Research questions",
    state: "shaping",
    counts,
    attention: null,
    research: true,
  };
  milestoneList.mockReset().mockResolvedValue([milestone]);
  epicList.mockReset().mockResolvedValue([researchEpic]);
  storyListForProject
    .mockReset()
    .mockResolvedValue([
      question("s1", "FLY-2", "Which stores can work offline?", "in_review"),
      question("s2", "FLY-3", "What does sync cost per day?", "ready"),
    ]);
  rosterRows.mockReset().mockResolvedValue([figures("s1"), figures("s2")]);
  milestoneProgress.mockReset().mockResolvedValue({
    milestoneId: "m1",
    title: "Offline mode",
    exitTest: "A developer works a day with no network",
    state: "shaping",
    current: true,
    nextMilestoneTitle: null,
    counts,
    epicsDone: 0,
    epicsTotal: 1,
    epics: [epic],
  });
});

describe("StoryBoard: a foggy idea's Milestone", () => {
  it("shows the Milestone in Shaping with its research questions as Story rows", async () => {
    render(
      <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <StoryBoard projectId="p1" projectName="Threadfin" />
      </QueryClientProvider>,
    );

    const header = await screen.findByRole("region", { name: /Offline mode/ });
    expect(within(header).getAllByText("Shaping").length).toBeGreaterThan(0);
    const list = await screen.findByRole("list", { name: "Research questions Stories" });
    const card = list.closest("section")!;
    expect(within(card).getByText("Research")).toBeInTheDocument();
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(2));
    expect(within(list).getByText("Which stores can work offline?")).toBeInTheDocument();
    expect(within(list).getByText("What does sync cost per day?")).toBeInTheDocument();
  });
});
