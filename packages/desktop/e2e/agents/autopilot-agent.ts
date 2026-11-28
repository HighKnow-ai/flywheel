/**
 * The agent of the Autopilot flow (#2115): every Story's session commits its own file, named after the
 * Story's key in the Context packet, and hands off. The Stories hold a Task already (the seed adds it), so
 * the hand-off is the one board call, and four sessions at once leave one trace whatever their order.
 * After a Correction the packet carries the review comments, and the agent commits a fix beside the file.
 */
import type { AgentScript } from "../core";
import { CHANGES_REQUESTED } from "./review-agent";

const KEY = String.raw`{{prompt:Context packet: ([A-Z]+-\d+)}}`;

export const AUTOPILOT_AGENT: AgentScript = [
  { unless: CHANGES_REQUESTED, commit: { path: `src/${KEY}.txt`, content: `${KEY} first try\n` } },
  { when: CHANGES_REQUESTED, commit: { path: `src/${KEY}-fix.txt`, content: `${KEY} fixed\n` } },
  { name: "handoff", arguments: { next_session_must_know: "Done.", decisions: "", adrs: [] } },
];

/** The environment of the core: Autopilot ticks every second, so an Epic lands in seconds. */
export const AUTOPILOT_ENV = { FLYWHEEL_AUTOPILOT_TICK_MS: "1000" };
