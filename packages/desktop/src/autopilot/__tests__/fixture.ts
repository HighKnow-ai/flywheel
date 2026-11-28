import type { AutopilotBandDto } from "../../adapters/tauri";

const story = (n: number, title: string) => ({ storyId: `s${n}`, key: `FLY-${n}`, title });

/** A band with every state filled: Autopilot on for two Epics, two sessions, a forming Batch, a Batch at the gate,
 * and one Returned Story. */
export function fullBand(overrides: Partial<AutopilotBandDto> = {}): AutopilotBandDto {
  return {
    paused: false,
    sessionCap: 4,
    epics: [
      { epicId: "e8", key: "FLY-8", title: "Epic shaping", grantedAt: "2026-11-28T08:00:00.000+00:00" },
      { epicId: "e9", key: "FLY-9", title: "Review card", grantedAt: "2026-11-28T09:00:00.000+00:00" },
    ],
    running: [
      {
        story: story(31, "The Round dock shows the current Round"),
        sessionId: "r1",
        startedAt: "2026-11-28T09:48:00.000+00:00",
        doingTaskTitle: "Write round-dock.test.tsx",
      },
      {
        story: story(33, "Accept all recommended answers"),
        sessionId: "r2",
        startedAt: "2026-11-28T09:56:00.000+00:00",
        doingTaskTitle: null,
      },
    ],
    forming: {
      batchId: "b15",
      openedAt: "2026-11-28T09:54:00.000+00:00",
      closesAt: "2026-11-28T10:04:00.000+00:00",
      size: 4,
      stories: [story(32, "A spec change is decided in place"), story(42, "Removed lines are struck on pale red")],
    },
    gate: {
      batchId: "b14",
      state: "landing",
      startedAt: "2026-11-28T09:48:00.000+00:00",
      expectedMinutes: 20,
      gateReruns: 0,
      requestUrl: null,
      note: null,
      stories: [story(34, "Ghost rows on the Roadmap strip"), story(35, "The Stage bar closes Stage 3")],
    },
    returned: [
      {
        story: story(36, "A refused session keeps its challenge"),
        corrections: 2,
        of: 3,
        reason: "e2e flow failed in the gate",
      },
    ],
    landedToday: { stories: 7, batches: 2 },
    ...overrides,
  };
}

export const IDLE_BAND: AutopilotBandDto = {
  paused: false,
  sessionCap: 4,
  epics: [],
  running: [],
  forming: null,
  gate: null,
  returned: [],
  landedToday: { stories: 0, batches: 0 },
};
