/**
 * The parts of the Epic Proposal view (#2116): an exception card, the Story table and the wave graph.
 * Each is a pure read of `EpicProposalDto`; the choices on a card go up through `onChoose`.
 *
 * Autopilot never wears yellow here: a card that needs the Developer is drawn in the running blue and a
 * missing Check in the destructive text role.
 */
import { useState } from "react";
import { cn } from "@highknow/design";
import { Bot, ChevronRight, FlaskConical, TriangleAlert, Undo2, User } from "lucide-react";
import type {
  EpicProposalDto,
  ProposalChoiceDto,
  ProposalExceptionReasonDto,
  ProposalStoryDto,
  ProposalTakenByDto,
} from "../adapters/tauri";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";

export function reasonText(reason: ProposalExceptionReasonDto): string {
  switch (reason.kind) {
    case "prepareOnly":
      return "Prepare-only: Autopilot builds it to review and never merges it.";
    case "noCheck":
      return `${reason.criteria.length === 1 ? "A criterion has" : `${reason.criteria.length} criteria have`} no Check, so Autopilot cannot accept it.`;
    case "parked":
      return `Parked: ${reason.reason}`;
    case "shapeCheck":
      return `Shape check: ${reason.reasons.join(" ")}`;
  }
}

const TAKEN_WORD: Record<ProposalTakenByDto, string> = { autopilot: "Autopilot", you: "You", shaping: "Shaping" };

function TakenBy({ by }: { by: ProposalTakenByDto }) {
  const Icon = by === "autopilot" ? Bot : by === "you" ? User : FlaskConical;
  return (
    <span className="inline-flex items-center gap-1">
      <Icon aria-hidden="true" className="size-3.5" />
      {TAKEN_WORD[by]}
    </span>
  );
}

export function ExceptionCard({
  story,
  busy,
  onChoose,
}: {
  story: ProposalStoryDto;
  busy: boolean;
  onChoose: (storyId: string, choice: ProposalChoiceDto | null) => void;
}) {
  const prepareOnlyAlone = story.reasons.length === 1 && story.reasons[0]?.kind === "prepareOnly";
  const unchecked = story.reasons.flatMap((r) => (r.kind === "noCheck" ? r.criteria : []));
  return (
    <li
      aria-label={`${story.key} stays with you`}
      className={cn(
        "grid content-start gap-2 rounded-md border p-3",
        story.choice ? "border-border bg-card" : "border-running-border bg-running-muted",
      )}
    >
      <div className="flex items-center gap-2">
        <span className="font-mono text-small font-semibold">{story.key}</span>
        {story.choice && <Badge variant="outline">Settled</Badge>}
      </div>
      <p className="m-0 text-small font-semibold">{story.title}</p>
      {story.reasons.map((r) => (
        <p key={r.kind} className="m-0 text-small">
          {reasonText(r)}
        </p>
      ))}
      {unchecked.map((statement) => (
        <p key={statement} className="m-0 border-l-2 border-running-border pl-2 text-small italic">
          “{statement}”
        </p>
      ))}
      {story.choice ? (
        <div className="flex flex-wrap items-center gap-2 text-small">
          <span>
            {story.choice === "shaping"
              ? "Stays in Shaping until Shaping adds a Check. The other Stories start."
              : "Stays with you. Autopilot never merges it."}
          </span>
          <Button size="xs" variant="ghost" disabled={busy} onClick={() => onChoose(story.id, null)}>
            <Undo2 aria-hidden="true" />
            Undo
          </Button>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          {!prepareOnlyAlone && (
            <Button size="xs" variant="outline" disabled={busy} onClick={() => onChoose(story.id, "shaping")}>
              <FlaskConical aria-hidden="true" />
              Ask Shaping for a Check
            </Button>
          )}
          <Button size="xs" variant="outline" disabled={busy} onClick={() => onChoose(story.id, "owner")}>
            <User aria-hidden="true" />
            {prepareOnlyAlone ? "I run it" : "I judge it at review"}
          </Button>
        </div>
      )}
    </li>
  );
}

const usd = (n: number) => `$${n.toFixed(2)}`;

/** The Story's spend line and its cap; Accept approves the cap. */
function SpendLine({ spend }: { spend: ProposalStoryDto["spend"] }) {
  if (spend.capUsd === null) {
    return <span className="text-muted-foreground">No cap</span>;
  }
  return (
    <span>
      {spend.lineUsd === null ? "No line" : usd(spend.lineUsd)}
      <span className="text-muted-foreground"> of </span>
      {usd(spend.capUsd)} cap
    </span>
  );
}

const LANE_WORDS = { contained: "Contained", wide: "Wide", one_way: "One-way" } as const;

function LaneCell({ lane }: { lane: ProposalStoryDto["lane"] }) {
  if (lane === null) return <span className="text-muted-foreground">No lane yet</span>;
  return (
    <span>
      {LANE_WORDS[lane.lane]}
      <span className="text-muted-foreground"> · {lane.source === "shaping" ? "guessed" : "read from the diff"}</span>
    </span>
  );
}

function StoryRow({ story }: { story: ProposalStoryDto }) {
  const [open, setOpen] = useState(false);
  const missing = story.checks < story.criteria.length;
  return (
    <>
      <tr className="border-t border-border hover:bg-accent">
        <td className="px-3 py-2">
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen((o) => !o)}
            className="inline-flex items-center gap-2 text-left"
          >
            <ChevronRight
              aria-hidden="true"
              className={cn("size-3.5 shrink-0 transition-transform", open && "rotate-90")}
            />
            <span className="font-mono font-semibold">{story.key}</span>
            <span>{story.title}</span>
          </button>
        </td>
        <td className="px-3 py-2 tabular-nums">{story.wave}</td>
        <td className={cn("px-3 py-2 tabular-nums", missing && "font-semibold text-destructive-text")}>
          {story.checks}/{story.criteria.length}
        </td>
        <td className="px-3 py-2">{story.size ?? <span className="text-muted-foreground">No size</span>}</td>
        <td className="px-3 py-2">
          <LaneCell lane={story.lane} />
        </td>
        <td className="px-3 py-2 tabular-nums">
          <SpendLine spend={story.spend} />
        </td>
        <td className="px-3 py-2">
          <TakenBy by={story.takenBy} />
        </td>
      </tr>
      {open && (
        <tr className="bg-muted">
          <td colSpan={7} className="px-10 py-2">
            <ul className="m-0 grid list-none gap-1.5 p-0">
              {story.criteria.map((c) => (
                <li key={c.id} className="grid gap-0.5">
                  <span>{c.statement}</span>
                  {c.hasCheck ? (
                    <span className="text-meta text-muted-foreground">Has a Check</span>
                  ) : (
                    <span className="inline-flex items-center gap-1 text-meta font-semibold text-destructive-text">
                      <TriangleAlert aria-hidden="true" className="size-3.5" />
                      No Check: cannot run on Autopilot
                    </span>
                  )}
                </li>
              ))}
            </ul>
          </td>
        </tr>
      )}
    </>
  );
}

export function StoryTable({ stories }: { stories: ProposalStoryDto[] }) {
  return (
    <div className="overflow-x-auto rounded-lg border border-border">
      <table className="w-full border-collapse text-small">
        <thead className="bg-muted text-left text-meta uppercase tracking-wide text-subtle-foreground">
          <tr>
            <th className="px-3 py-2 font-semibold">Story</th>
            <th className="px-3 py-2 font-semibold">Wave</th>
            <th className="px-3 py-2 font-semibold">Checks</th>
            <th className="px-3 py-2 font-semibold">Size</th>
            <th className="px-3 py-2 font-semibold">Lane</th>
            <th className="px-3 py-2 font-semibold">Spend</th>
            <th className="px-3 py-2 font-semibold">Who</th>
          </tr>
        </thead>
        <tbody>
          {stories.map((s) => (
            <StoryRow key={s.id} story={s} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** The order: one column for each wave. A dashed edge marks a Story that waits on a Story that stays with
 * the Developer, so it waits for the Developer's merge. */
export function WaveGraph({ proposal }: { proposal: EpicProposalDto }) {
  const byId = new Map(proposal.stories.map((s) => [s.id, s]));
  return (
    <ol className="m-0 flex list-none gap-4 overflow-x-auto p-0" aria-label="Waves">
      {proposal.waves.map((ids, i) => (
        <li key={i} className="grid min-w-48 content-start gap-2">
          <p className="m-0 text-meta font-semibold uppercase tracking-wide text-subtle-foreground">Wave {i + 1}</p>
          <ul className="m-0 grid list-none gap-2 p-0">
            {ids.map((id) => {
              const s = byId.get(id);
              if (!s) return null;
              return (
                <li key={id} className="grid gap-1 rounded-md border border-border bg-card p-2 text-small">
                  <span>
                    <span className="font-mono font-semibold">{s.key}</span> <TakenBy by={s.takenBy} />
                  </span>
                  {s.blockedBy.map((b) => (
                    <span
                      key={b.storyId}
                      data-edge={b.waitsOnOwner ? "waits-on-owner" : "blocked"}
                      className={cn(
                        "w-fit border-b text-meta text-muted-foreground",
                        b.waitsOnOwner ? "border-dashed border-foreground" : "border-solid border-border",
                      )}
                    >
                      {b.waitsOnOwner ? `waits for your merge of ${b.key}` : `after ${b.key}`}
                    </span>
                  ))}
                </li>
              );
            })}
          </ul>
        </li>
      ))}
    </ol>
  );
}
