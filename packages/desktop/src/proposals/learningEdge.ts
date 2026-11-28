import type { ProposalDto } from "../adapters/tauri";

/**
 * A learning-edge Proposal: a constraint the retro pass drew from the Run ledger (GLOSSARY.md, "Learning edge").
 * No session filed it; its payload names its source. The triage drawer gives these their own group.
 */
export function isLearningEdge(p: ProposalDto): boolean {
  return (p.payload as { source?: unknown } | null)?.source === "learning_edge";
}
