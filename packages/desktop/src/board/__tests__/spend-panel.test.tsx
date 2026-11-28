/**
 * Behaviour under test (issue #2117): a Story in Shaping shows its spend line and cap, and the Developer sets
 * them there; a blank field clears one, a refusal from the core is said in place, and a Story out of Shaping
 * shows no control because its cap froze when the Epic was accepted.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { SpendPanel } from "../SpendPanel";
import type { StoryDto } from "../../adapters/tauri";

const storySpendGet = vi.fn();
const storySpendSet = vi.fn();

vi.mock("../../adapters/tauri", async () => {
  const actual = await vi.importActual<typeof import("../../adapters/tauri")>("../../adapters/tauri");
  return {
    ...actual,
    storySpendGet: (...args: unknown[]) => storySpendGet(...args),
    storySpendSet: (...args: unknown[]) => storySpendSet(...args),
  };
});

function story(state: string): StoryDto {
  return { id: "s1", projectId: "p1", epicId: "e1", key: "FLY-7", title: "Parse", state } as StoryDto;
}

function renderPanel(state = "shaping") {
  return render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <SpendPanel projectId="p1" story={story(state)} />
    </QueryClientProvider>,
  );
}

const line = () => screen.findByLabelText("Spend line in dollars");
const cap = () => screen.findByLabelText("Spend cap in dollars");

beforeEach(() => {
  storySpendGet.mockReset();
  storySpendSet.mockReset();
  storySpendGet.mockResolvedValue({ lineUsd: 2, capUsd: 8, capApproved: false });
  storySpendSet.mockResolvedValue(undefined);
});

describe("SpendPanel", () => {
  it("shows the line and the cap a Shaping Story holds", async () => {
    renderPanel();
    expect(await line()).toHaveValue("2");
    expect(await cap()).toHaveValue("8");
  });

  it("sets the line and the cap the Developer typed", async () => {
    renderPanel();
    fireEvent.change(await line(), { target: { value: "3.5" } });
    fireEvent.change(await cap(), { target: { value: "12" } });
    fireEvent.click(screen.getByRole("button", { name: "Save spend for FLY-7" }));
    await waitFor(() => expect(storySpendSet).toHaveBeenCalledWith("s1", 3.5, 12));
  });

  it("clears a figure when its field is left blank", async () => {
    renderPanel();
    fireEvent.change(await cap(), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Save spend for FLY-7" }));
    await waitFor(() => expect(storySpendSet).toHaveBeenCalledWith("s1", 2, null));
  });

  it("refuses text that is no amount without asking the core", async () => {
    renderPanel();
    fireEvent.change(await cap(), { target: { value: "lots" } });
    fireEvent.click(screen.getByRole("button", { name: "Save spend for FLY-7" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("dollar amount");
    expect(storySpendSet).not.toHaveBeenCalled();
  });

  it("says the core's refusal in place", async () => {
    storySpendSet.mockRejectedValue("the spend line ($9.00) is over the cap ($8.00)");
    renderPanel();
    fireEvent.change(await line(), { target: { value: "9" } });
    fireEvent.click(screen.getByRole("button", { name: "Save spend for FLY-7" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("over the cap");
  });

  it("shows nothing for a Story out of Shaping", () => {
    renderPanel("ready");
    expect(screen.queryByRole("region", { name: "Spend" })).toBeNull();
    expect(storySpendGet).not.toHaveBeenCalled();
  });
});
