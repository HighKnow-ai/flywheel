import type { ProposalDto } from "../adapters/tauri";

/** What an Intake Proposal says of the GitHub issue it came from (`core/src/domain/intake.rs`). */
export interface IntakeInfo {
  number: number;
  author: string;
  url: string;
  outside: boolean;
  issueTitle: string;
  note: { epic: string | null; kind: string | null; criterion: string | null; riskLane: string | null };
}

export function intakeOf(p: ProposalDto): IntakeInfo | null {
  const raw = (p.payload as { intake?: Record<string, unknown> } | null)?.intake;
  if (!raw || typeof raw.number !== "number") return null;
  const note = (raw.note ?? {}) as Record<string, unknown>;
  const text = (v: unknown) => (typeof v === "string" && v.trim() !== "" ? v : null);
  return {
    number: raw.number,
    author: String(raw.author ?? ""),
    url: String(raw.url ?? ""),
    outside: raw.outside === true,
    issueTitle: String(raw.issue_title ?? ""),
    note: {
      epic: text(note.epic),
      kind: text(note.kind),
      criterion: text(note.criterion),
      riskLane: text(note.risk_lane),
    },
  };
}

/**
 * A Proposal the mirror filed after someone edited a mirrored issue on GitHub: the issue's number, or `null` for
 * a Proposal filed before the payload carried it. `undefined` when GitHub did not file the Proposal.
 */
export function putBackIssueOf(p: ProposalDto): number | null | undefined {
  const payload = p.payload as { source?: unknown; issue?: unknown; intake?: unknown } | null;
  if (payload?.source !== "github" || payload.intake !== undefined) return undefined;
  return typeof payload.issue === "number" ? payload.issue : null;
}
