import type { NeedsYouKind } from "../adapters/tauri";

/**
 * The Needs-you kinds as the core's one table holds them (`core/src/query/needs_you_kinds.rs`), for the tests'
 * fixtures. `needs-you-kinds.test.ts` fails when this copy and the core's table differ. The Epic Proposal's rank
 * (5) is held in the core and has no row here yet.
 */
export const NEEDS_YOU_KINDS: Record<NeedsYouKind, { rank: number; label: string }> = {
  gated_action: { rank: 1, label: "Gated action" },
  permission_request: { rank: 1, label: "Permission request" },
  question: { rank: 1, label: "Question" },
  escalated: { rank: 2, label: "Escalated" },
  parked: { rank: 3, label: "Parked" },
  stopped: { rank: 4, label: "Stopped" },
  review: { rank: 6, label: "Review" },
  judged_on: { rank: 6, label: "Judged-on change" },
  yours: { rank: 7, label: "Yours" },
  confirm_exit_test: { rank: 8, label: "Confirm exit test" },
  proposals: { rank: 9, label: "Proposals" },
  shaping_round: { rank: 10, label: "Shaping Round" },
};

/** The rank, the label and the empty Autopilot payloads of an item of `kind`. */
export function kindFields(kind: NeedsYouKind) {
  return {
    rank: NEEDS_YOU_KINDS[kind].rank,
    label: NEEDS_YOU_KINDS[kind].label,
    escalation: null,
    parked: null,
    yours: null,
  };
}
