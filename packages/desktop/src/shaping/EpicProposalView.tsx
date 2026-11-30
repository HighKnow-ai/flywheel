/**
 * The Epic Proposal (#2116, decision #2093): an Epic whose Shaping is done, waiting for the Developer's one
 * decision. Laid out with the exceptions first: a verdict line, a card for each Story that stays with the
 * Developer, the two actions, every Story in a table, the order as waves, then the folded spec and what
 * Autopilot does on acceptance.
 *
 * Lane and spend exceptions arrive with unattended Shaping (#2117): each is one more reason the core
 * returns, drawn by `reasonText` and settled on its own card. The assumptions Shaping made come after
 * the actions.
 */
import { useState } from "react";
import { Textarea, cn } from "@highknow/design";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Bot, Check, ChevronDown, MessageSquare } from "lucide-react";
import {
  epicProposalAccept,
  epicProposalChoose,
  epicProposalGet,
  epicProposalSendBack,
  type EpicProposalDto,
  type ProposalChoiceDto,
} from "../adapters/tauri";
import { errorText } from "../board/StoryControls";
import { Button } from "@/components/Button";
import { Assumptions } from "./EpicProposalAssumptions";
import { ExceptionCard, StoryTable, WaveGraph } from "./EpicProposalParts";

export function epicProposalKey(projectId: string, epicId: string) {
  return ["board", projectId, "epic-proposal", epicId] as const;
}

/** The Proposal of an Epic, or `null` when it waits for no decision. */
export function useEpicProposal(projectId: string, epicId: string) {
  return useQuery({
    queryKey: epicProposalKey(projectId, epicId),
    queryFn: () => epicProposalGet(epicId),
  });
}

export function verdictLine(v: EpicProposalDto["verdict"]): string {
  return `Autopilot can take ${v.autopilot} of ${v.total} ${v.total === 1 ? "Story" : "Stories"} on its own.`;
}

function verdictDetail(v: EpicProposalDto["verdict"]): string {
  const parts: string[] = [];
  if (v.needYou > 0) parts.push(`${v.needYou} need you first.`);
  if (v.withYou > 0) parts.push(`${v.withYou} stay with you.`);
  if (v.inShaping > 0) parts.push(`${v.inShaping} stay in Shaping.`);
  return parts.length > 0 ? parts.join(" ") : "Nothing needs you first.";
}

export function EpicProposalView({ projectId, proposal }: { projectId: string; proposal: EpicProposalDto }) {
  const queryClient = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [sendingBack, setSendingBack] = useState(false);
  const [note, setNote] = useState("");
  const [specOpen, setSpecOpen] = useState(false);

  const settled = async () => {
    setError(null);
    await queryClient.invalidateQueries({ queryKey: ["board", projectId] });
  };
  const accept = useMutation({
    mutationFn: () => epicProposalAccept(proposal.epicId),
    onSuccess: settled,
    onError: (e) => setError(errorText(e)),
  });
  const sendBack = useMutation({
    mutationFn: () => epicProposalSendBack(proposal.epicId, note),
    onSuccess: settled,
    onError: (e) => setError(errorText(e)),
  });
  const choose = useMutation({
    mutationFn: (args: { storyId: string; choice: ProposalChoiceDto | null }) =>
      epicProposalChoose(args.storyId, args.choice),
    onSuccess: settled,
    onError: (e) => setError(errorText(e)),
  });
  const busy = accept.isPending || sendBack.isPending || choose.isPending;
  const acceptWord = proposal.firstStartKey ? `Accept: start ${proposal.firstStartKey} now` : "Accept";

  return (
    <div className="mx-auto grid w-full max-w-[1120px] gap-6 pb-24">
      <section aria-label="Epic Proposal" className="grid gap-4 rounded-lg border border-border bg-card p-5">
        <div className="grid gap-1">
          <p className="m-0 text-meta font-semibold uppercase tracking-wide text-subtle-foreground">
            Epic Proposal · {proposal.key} {proposal.title}
          </p>
          <h2 className="m-0 text-title text-balance">{verdictLine(proposal.verdict)}</h2>
          <p className="m-0 text-body text-muted-foreground">{verdictDetail(proposal.verdict)}</p>
        </div>

        {proposal.exceptions.length > 0 && (
          <ul aria-label="Stories that stay with you" className="m-0 grid list-none gap-3 p-0 md:grid-cols-2">
            {proposal.exceptions.map((s) => (
              <ExceptionCard
                key={s.id}
                story={s}
                busy={busy}
                onChoose={(storyId, choice) => choose.mutate({ storyId, choice })}
              />
            ))}
          </ul>
        )}

        {error && (
          <p role="alert" className="m-0 text-small text-destructive-text">
            {error}
          </p>
        )}

        {sendingBack ? (
          <div className="grid w-full gap-2">
            <Textarea
              autoFocus
              aria-label="Note to Shaping"
              value={note}
              onChange={(e) => setNote(e.target.value)}
              placeholder="What should Shaping change? The Epic goes back to Shaping with this note."
              className="min-h-20"
            />
            <div className="flex gap-2">
              <Button disabled={busy || !note.trim()} onClick={() => sendBack.mutate()}>
                <MessageSquare aria-hidden="true" />
                Send back to Shaping
              </Button>
              <Button variant="ghost" disabled={busy} onClick={() => setSendingBack(false)}>
                Cancel
              </Button>
            </div>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <Button disabled={busy} onClick={() => accept.mutate()}>
              <Check aria-hidden="true" />
              {acceptWord}
            </Button>
            <Button variant="outline" disabled={busy} onClick={() => setSendingBack(true)}>
              <MessageSquare aria-hidden="true" />
              Send back to Shaping
            </Button>
          </div>
        )}
      </section>

      <Assumptions assumptions={proposal.assumptions} />

      <section className="grid gap-2">
        <h3 className="m-0 text-section">All Stories</h3>
        <StoryTable stories={proposal.stories} />
      </section>

      <section className="grid gap-2">
        <h3 className="m-0 text-section">Order</h3>
        <WaveGraph proposal={proposal} />
      </section>

      <section className="grid gap-2">
        <button
          type="button"
          aria-expanded={specOpen}
          onClick={() => setSpecOpen((o) => !o)}
          className="inline-flex w-fit items-center gap-1 text-section font-semibold"
        >
          <ChevronDown aria-hidden="true" className={cn("size-4 transition-transform", specOpen && "rotate-180")} />
          The Epic spec from Ideation
        </button>
        {specOpen && (
          <dl className="m-0 grid gap-3 rounded-lg border border-border bg-card p-4">
            {(
              [
                ["Problem", proposal.problem],
                ["Scope", proposal.scope],
                ["Out of scope", proposal.outOfScope],
                ["Exit test", proposal.exitTest],
              ] as const
            ).map(([label, text]) => (
              <div key={label} className="grid gap-0.5">
                <dt className="text-meta font-semibold uppercase tracking-wide text-subtle-foreground">{label}</dt>
                <dd className="m-0 text-pretty text-body">{text ?? "—"}</dd>
              </div>
            ))}
          </dl>
        )}
        <div className="grid gap-2 text-muted-foreground">
          <p className="m-0 inline-flex items-center gap-1.5 text-meta font-semibold uppercase tracking-wide">
            <Bot aria-hidden="true" className="size-3.5" /> What Autopilot does on acceptance
          </p>
          <ul className="m-0 grid list-none gap-1.5 p-0 text-small">
            <li>Starts the Stories of wave 1 at once, then each Story when its blockers have landed on main.</li>
            <li>Accepts a criterion when its Check passes on the run of record.</li>
            <li>Never merges a Story that stays with you.</li>
          </ul>
        </div>
      </section>
    </div>
  );
}
