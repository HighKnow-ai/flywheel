/**
 * The andon strip (direction.md § Direction contract, § Click and navigation model): one lamp per live
 * Story session across the top of every screen, in every project, so "where is the agent" and "what needs
 * me" always have the same answer.
 *
 * A lamp is lit yellow while its session is Waiting on you, blue while its agent works, and red while its
 * Story is Stopped (Running, with no live session and no hand-off). Each lamp names the Story and what it
 * waits on or is doing, and always carries an icon and a word, never the hue alone. Order: Waiting on you
 * first (longest waiting first), then Running, then Stopped. A lamp that does not fit folds into a
 * "+n more" lamp that opens All agents. With nothing running the strip keeps its height and says so.
 *
 * Clicking a lamp opens its Story, never its session (spec §7's click model, issue #104). The lamp of the
 * Story the developer is on carries a white outline.
 *
 * A shaping session has no Story, so it is no fleet row; but while it is held on a Round it is Waiting on
 * you, and its Round lights a lamp of its own among the waiting ones (issue #124): the Epic's key and title,
 * "Round n · Waiting on you", and a click opens the Epic's shaping view, where the dock takes the answers.
 * Working between Rounds it is an agent at work, so it lights a running lamp among the Story sessions' (issue
 * #239): the Epic, Milestone or Roadmap it shapes, "Shaping" and for how long, opening the same view.
 *
 * Everything here is read from the fleet's one app-wide query (`useFleet`), the same read the sidebar and
 * All agents use, so the three can never disagree. A Stopped lamp reads its ending label from the same
 * `story_stopped` query the Story's own row uses.
 *
 * The figure under "Agents" is `agentCount`: the live sessions, as GLOSSARY.md defines an agent (issue #199).
 * It is not the number of lamps: a Stopped Story lights a lamp but has no live session.
 *
 * A lamp lighting is the world's one authored moment (DESIGN.md § Motion): when a session turns Waiting on you its
 * lamp changes colour in place over `--duration-lamp` while a yellow glow rises under it. Under reduced motion only
 * the colour changes; the lit lamp keeps no glow. A lamp's details are in its Tooltip.
 */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/Button";
import { Tooltip, TooltipContent, TooltipTrigger, cn } from "@highknow/design";
import { Activity, ChevronRight, CirclePause, Hand, LoaderCircle } from "lucide-react";
import { AutopilotStripBlock } from "../autopilot/AutopilotStripBlock";
import { storyStopped, type FleetRowDto, type ShapingFleetRowDto, type WaitingRoundDto } from "../adapters/tauri";
import { endingWords } from "../board/StoryControls";
import { useFleet, useWaitingRounds } from "../fleet/useFleet";
import {
  isRoundHere,
  shapingSessionWords,
  useOpenWaitingRound,
  usePlaceBoardId,
  usePlaceShapingId,
  waitingRoundWords,
} from "../fleet/waitingRound";
import { formatAge } from "../legend/runStatus";
import { prefersReducedMotion } from "../session/FeedRow";
import { useUiStore } from "../state/uiStore";

export type LampTone = "waiting" | "running" | "stopped";

export interface LampData {
  tone: LampTone;
  row: FleetRowDto;
}

const LAMP_WIDTH = 248;
const LAMP_GAP = 8;
/** The "+n more" lamp is narrower: it carries a count and a word. */
const MORE_WIDTH = 136;

function isLive(row: FleetRowDto): boolean {
  return row.runStatus === "running" || row.runStatus === "blocked";
}

/**
 * How many agents there are (GLOSSARY.md: an agent is a live session, one running or Waiting on you, whether it
 * carries out a Story or shapes a record). The fleet read holds every Story session in `rows` and every live
 * shaping session in `shaping` (issue #239), working between Rounds or held on one; a waiting Round's session is
 * one of those too. A session in more than one is counted once. The rail and All agents count with this too.
 */
export function agentCount(rows: FleetRowDto[], rounds: WaitingRoundDto[], shaping: ShapingFleetRowDto[] = []): number {
  const live = new Set(rows.filter(isLive).map((row) => row.sessionId));
  for (const round of rounds) live.add(round.sessionId);
  for (const row of shaping) live.add(row.sessionId);
  return live.size;
}

/** Every lamp the fleet read implies, in strip order. Pure, so the order is testable on its own. */
export function lampsFromFleet(rows: FleetRowDto[]): LampData[] {
  const live = rows.filter(isLive);
  const liveStories = new Set(live.map((row) => row.storyId));
  const waiting = live
    .filter((row) => row.fleetState === "blocked")
    .sort((a, b) => (a.blockedSince ?? a.startedAt).localeCompare(b.blockedSince ?? b.startedAt));
  const running = live
    .filter((row) => row.fleetState !== "blocked")
    .sort((a, b) => a.startedAt.localeCompare(b.startedAt));
  // Stopped: a Running Story whose newest session has ended. One lamp per Story, from that newest session.
  const newestEnded = new Map<string, FleetRowDto>();
  for (const row of rows) {
    if (isLive(row) || row.storyState !== "running" || liveStories.has(row.storyId)) continue;
    const seen = newestEnded.get(row.storyId);
    if (!seen || row.startedAt > seen.startedAt) newestEnded.set(row.storyId, row);
  }
  const stopped = [...newestEnded.values()].sort((a, b) => (a.endedAt ?? "").localeCompare(b.endedAt ?? ""));
  return [
    ...waiting.map((row) => ({ tone: "waiting" as const, row })),
    ...running.map((row) => ({ tone: "running" as const, row })),
    ...stopped.map((row) => ({ tone: "stopped" as const, row })),
  ];
}

/** A lamp on the strip: a Story session's, a shaping Round's while a live session is held on it, or a shaping
 * session's while it works between Rounds (issue #239). */
export type StripLamp =
  | { kind: "session"; id: string; tone: LampTone; key: string; lamp: LampData }
  | { kind: "round"; id: string; tone: "waiting"; key: string; since: string; round: WaitingRoundDto }
  | { kind: "shaping"; id: string; tone: "running"; key: string; since: string; row: ShapingFleetRowDto };

/** Every lamp on the strip, in strip order: Waiting on you first (Story sessions and shaping Rounds
 * together, longest waiting first), then Running (Story sessions and working shaping sessions together,
 * longest running first), then Stopped. A shaping session held on a Round lights its Round's lamp, never a
 * second one. Pure, so the order is testable. */
export function stripLamps(
  rows: FleetRowDto[],
  rounds: WaitingRoundDto[],
  shaping: ShapingFleetRowDto[] = [],
): StripLamp[] {
  const sessions = lampsFromFleet(rows).map((lamp): StripLamp => ({
    kind: "session",
    id: lamp.row.sessionId,
    tone: lamp.tone,
    key: lamp.row.storyKey,
    lamp,
  }));
  const since = (l: StripLamp) => (l.kind === "session" ? (l.lamp.row.blockedSince ?? l.lamp.row.startedAt) : l.since);
  const waiting = [
    ...sessions.filter((l) => l.tone === "waiting"),
    ...rounds.map((round): StripLamp => ({
      kind: "round",
      id: round.roundId,
      tone: "waiting",
      key: waitingRoundWords(round).key,
      since: round.waitingSince,
      round,
    })),
  ].sort((a, b) => since(a).localeCompare(since(b)));
  const held = new Set(rounds.map((round) => round.sessionId));
  const running = [
    ...sessions.filter((l) => l.tone === "running"),
    ...shaping
      .filter((row) => !held.has(row.sessionId))
      .map((row): StripLamp => ({
        kind: "shaping",
        id: row.sessionId,
        tone: "running",
        key: shapingSessionWords(row).key,
        since: row.startedAt,
        row,
      })),
  ].sort((a, b) => since(a).localeCompare(since(b)));
  return [...waiting, ...running, ...sessions.filter((l) => l.tone === "stopped")];
}

/** How many lamps fit a strip of `width` px, keeping room for the "+n more" lamp when some do not. */
export function lampCapacity(width: number, count: number): number {
  const fit = (w: number) => Math.max(0, Math.floor((w + LAMP_GAP) / (LAMP_WIDTH + LAMP_GAP)));
  if (fit(width) >= count) return count;
  return Math.min(count, fit(width - MORE_WIDTH - LAMP_GAP));
}

function useWidth<T extends HTMLElement>(): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return undefined;
    setWidth(element.getBoundingClientRect().width || element.offsetWidth);
    const observer = new ResizeObserver((entries) => setWidth(entries[0]?.contentRect.width ?? 0));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [ref, width];
}

/** One clock for the whole strip, so every lamp's age moves together; once a minute is enough. */
function useMinuteTick(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(id);
  }, []);
  return now;
}

const BULB_ICON = { waiting: Hand, running: LoaderCircle, stopped: CirclePause } as const;
const TONE_WORD = { waiting: "Waiting on you", running: "Running", stopped: "Stopped" } as const;

function LampDetail({ lamp, now }: { lamp: LampData; now: number }) {
  const { row, tone } = lamp;
  const stoppedQuery = useQuery({
    queryKey: ["board", row.projectId, "stopped", row.storyId],
    queryFn: () => storyStopped(row.storyId),
    enabled: tone === "stopped",
  });
  if (tone === "waiting") return <>{`Waiting on you · ${formatAge(row.blockedSince ?? row.startedAt, now)}`}</>;
  if (tone === "stopped") {
    const stopped = stoppedQuery.data;
    const reason = stopped ? endingWords(stopped.endingReason) : null;
    return <>{`Stopped${reason ? `: ${reason}` : ""} · ${formatAge(row.endedAt ?? row.startedAt, now)}`}</>;
  }
  return <>{row.doingTaskTitle ? `Doing: ${row.doingTaskTitle}` : `Running · ${formatAge(row.startedAt, now)}`}</>;
}

/** A lamp's details, in full where the lamp truncates them: its subject, then what it waits on or is doing. */
function LampTip({ title, detail, children }: { title: ReactNode; detail: ReactNode; children: ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side="bottom" className="flex-col items-start gap-0.5">
        <span className="font-semibold">{title}</span>
        <span>{detail}</span>
      </TooltipContent>
    </Tooltip>
  );
}

/** The lamp's body, shared by a Story session's lamp and a shaping Round's. */
function lampClass(tone: LampTone, current: boolean) {
  return cn(
    // The lighting: colour and glow on the lamp duration; under reduced motion the colour alone, and no glow.
    "group/lamp flex h-13 shrink-0 items-center gap-2.5 rounded-lg border px-2.5 text-left transition-[background-color,border-color,color,box-shadow] duration-(--duration-lamp) ease-(--ease) focus-visible:outline-strip-foreground motion-reduce:transition-colors",
    tone === "waiting"
      ? "border-attention bg-attention text-attention-foreground shadow-[0_2px_18px_-3px_color-mix(in_oklab,var(--attention)_60%,transparent)] hover:bg-attention/90 motion-reduce:shadow-none"
      : "border-white/10 bg-lamp text-strip-foreground shadow-[0_2px_18px_-3px_transparent] hover:bg-white/10",
    current && "outline-2 outline-offset-2 outline-strip-foreground",
  );
}

/** A shaping Round's lamp (issue #124): lit yellow, it names the Epic and the Round, and opens the Epic.
 * A roadmap Round's (issue #133) names the project's Roadmap and opens its board. */
export function RoundLamp({ round, current, now }: { round: WaitingRoundDto; current: boolean; now: number }) {
  const open = useOpenWaitingRound();
  const words = waitingRoundWords(round);
  return (
    <LampTip
      title={words.record}
      detail={`${words.round}, ${words.progress}, waiting ${formatAge(round.waitingSince, now)}`}
    >
      <button
        type="button"
        data-lamp="waiting"
        data-epic-id={round.epicId ?? undefined}
        data-milestone-id={round.milestoneId ?? undefined}
        data-roadmap-round={round.subject === "roadmap" ? round.projectId : undefined}
        aria-current={current ? "location" : undefined}
        aria-label={`Open ${words.record}, ${words.round} Waiting on you`}
        onClick={() => open(round)}
        style={{ width: LAMP_WIDTH }}
        className={lampClass("waiting", current)}
      >
        <span
          aria-hidden="true"
          className="flex size-7 shrink-0 items-center justify-center rounded-full bg-attention-foreground/10 text-attention-foreground"
        >
          <Hand size={16} strokeWidth={2} />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex min-w-0 items-baseline gap-1.5 text-small font-semibold">
            {words.key && <span className="shrink-0 font-mono text-meta font-normal">{words.key}</span>}
            <span className="truncate">{words.lampTitle}</span>
          </span>
          <span className="truncate text-meta font-semibold text-attention-foreground">
            {`${words.shortRound} · Waiting on you`}
          </span>
        </span>
        <ChevronRight aria-hidden="true" size={16} className="shrink-0 text-attention-foreground" />
      </button>
    </LampTip>
  );
}

/** A shaping session's lamp while it works between Rounds (issue #239): graphite with the blue bulb, like any
 * agent at work. It names the Epic (key and title), the Milestone or the Roadmap, says "Shaping" and for how
 * long, and opens the shaping view (or the Roadmap's board), where the session's dock is. */
export function ShapingLamp({ row, current, now }: { row: ShapingFleetRowDto; current: boolean; now: number }) {
  const open = useOpenWaitingRound();
  const words = shapingSessionWords(row);
  const pulse = !prefersReducedMotion();
  const detail = `Shaping · ${formatAge(row.startedAt, now)}`;
  return (
    <LampTip title={words.record} detail={detail}>
      <button
        type="button"
        data-lamp="running"
        data-shaping-session={row.sessionId}
        data-epic-id={row.epicId ?? undefined}
        data-milestone-id={row.milestoneId ?? undefined}
        data-roadmap-round={row.subject === "roadmap" ? row.projectId : undefined}
        aria-current={current ? "location" : undefined}
        aria-label={`Open ${words.record}, Shaping`}
        onClick={() => open(row)}
        style={{ width: LAMP_WIDTH }}
        className={lampClass("running", current)}
      >
        <span
          aria-hidden="true"
          className="flex size-7 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground"
        >
          <LoaderCircle size={16} strokeWidth={2} className={pulse ? "agent-pulse" : undefined} />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex min-w-0 items-baseline gap-1.5 text-small font-semibold">
            {words.key && <span className="shrink-0 font-mono text-meta font-normal">{words.key}</span>}
            <span className="truncate">{words.lampTitle}</span>
          </span>
          <span className="truncate text-meta text-strip-muted-foreground">{detail}</span>
        </span>
        <ChevronRight aria-hidden="true" size={16} className="shrink-0 text-strip-muted-foreground" />
      </button>
    </LampTip>
  );
}

export function Lamp({ lamp, current, now }: { lamp: LampData; current: boolean; now: number }) {
  const openStory = useUiStore((state) => state.openStory);
  const { row, tone } = lamp;
  const Bulb = BULB_ICON[tone];
  const pulse = tone === "running" && !prefersReducedMotion();
  const subject = `${row.storyKey} ${row.storyTitle}`.trim();
  return (
    <LampTip title={subject} detail={<LampDetail lamp={lamp} now={now} />}>
      <button
        type="button"
        data-lamp={tone}
        data-story-id={row.storyId}
        aria-current={current ? "location" : undefined}
        aria-label={`Open Story ${subject}, ${TONE_WORD[tone]}`}
        onClick={() => openStory(row.projectId, row.storyId)}
        style={{ width: LAMP_WIDTH }}
        className={lampClass(tone, current)}
      >
        <span
          aria-hidden="true"
          className={cn(
            "flex size-7 shrink-0 items-center justify-center rounded-full",
            tone === "waiting" && "bg-attention-foreground/10 text-attention-foreground",
            tone === "running" && "bg-primary text-primary-foreground",
            tone === "stopped" && "bg-destructive text-destructive-foreground",
          )}
        >
          <Bulb size={16} strokeWidth={2} className={pulse ? "agent-pulse" : undefined} />
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="flex min-w-0 items-baseline gap-1.5 text-small font-semibold">
            <span className="shrink-0 font-mono text-meta font-normal">{row.storyKey}</span>
            <span className="truncate">{row.storyTitle}</span>
          </span>
          <span
            className={cn(
              "truncate text-meta",
              tone === "waiting" ? "font-semibold text-attention-foreground" : "text-strip-muted-foreground",
            )}
          >
            <LampDetail lamp={lamp} now={now} />
          </span>
        </span>
        <ChevronRight
          aria-hidden="true"
          size={16}
          className={cn("shrink-0", tone === "waiting" ? "text-attention-foreground" : "text-strip-muted-foreground")}
        />
      </button>
    </LampTip>
  );
}

export function AndonStrip({ projectId, projectName }: { projectId?: string; projectName?: string } = {}) {
  const fleet = useFleet().data;
  const rows = fleet?.rows ?? [];
  const shaping = fleet?.shapingRows ?? [];
  const rounds = useWaitingRounds().data ?? [];
  const lamps = stripLamps(rows, rounds, shaping);
  const agents = agentCount(rows, rounds, shaping);
  const setFleetSurface = useUiStore((state) => state.setFleetSurface);
  const placeStoryId = useUiStore((state) =>
    state.activeSessionId ? state.activeSessionStoryId : state.currentStoryId,
  );
  const placeShapingId = usePlaceShapingId();
  // A roadmap Round's lamp is current on its project's board, with nothing open over it.
  const placeBoardId = usePlaceBoardId();
  const [laneRef, laneWidth] = useWidth<HTMLDivElement>();
  const now = useMinuteTick();
  const capacity = laneWidth > 0 ? lampCapacity(laneWidth, lamps.length) : lamps.length;
  const shown = lamps.slice(0, capacity);
  const hidden = lamps.length - shown.length;
  const hiddenTones = (["waiting", "running", "stopped"] as const).filter((tone) =>
    lamps.slice(shown.length).some((lamp) => lamp.tone === tone),
  );

  return (
    <section
      aria-label="Agents"
      className="flex h-18 shrink-0 items-center gap-3 border-b border-border bg-strip px-4 text-strip-foreground"
    >
      <div className="flex w-14 shrink-0 flex-col gap-0.5">
        <span className="font-condensed text-meta tracking-[0.06em] text-strip-muted-foreground uppercase">Agents</span>
        <span
          className="text-section leading-none font-semibold tabular-nums"
          aria-label={`${agents} ${agents === 1 ? "agent" : "agents"}`}
        >
          {agents}
        </span>
      </div>
      <div
        ref={laneRef}
        role="list"
        aria-label="Live sessions"
        className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden"
      >
        {lamps.length === 0 ? (
          <span role="listitem" className="text-small text-strip-muted-foreground">
            No agent running
          </span>
        ) : (
          <>
            {shown.map((lamp) => (
              <div role="listitem" key={lamp.id} className="shrink-0">
                {lamp.kind === "round" ? (
                  <RoundLamp
                    round={lamp.round}
                    current={isRoundHere(lamp.round, placeBoardId, placeShapingId)}
                    now={now}
                  />
                ) : lamp.kind === "shaping" ? (
                  <ShapingLamp row={lamp.row} current={isRoundHere(lamp.row, placeBoardId, placeShapingId)} now={now} />
                ) : (
                  <Lamp lamp={lamp.lamp} current={lamp.lamp.row.storyId === placeStoryId} now={now} />
                )}
              </div>
            ))}
            {hidden > 0 && (
              <div role="listitem" className="shrink-0">
                <Tooltip>
                  <TooltipTrigger asChild>
                    <button
                      type="button"
                      // A folded yellow lamp (a Story session's or a shaping Round's) is found in Waiting on you, which
                      // lists both; a folded blue lamp (a Story's or a shaping session's) in All agents, which lists both.
                      aria-label={`${hidden} more: ${hiddenTones.map((tone) => TONE_WORD[tone]).join(", ")}. Open ${
                        hiddenTones.includes("waiting") ? "Waiting on you" : "All agents"
                      }`}
                      onClick={() => setFleetSurface({ view: hiddenTones.includes("waiting") ? "queue" : "fleet" })}
                      style={{ width: MORE_WIDTH }}
                      className="flex h-13 items-center justify-center gap-1.5 rounded-lg border border-dashed whitespace-nowrap border-white/25 text-small font-semibold text-strip-foreground transition-colors duration-(--duration-state) ease-(--ease) hover:bg-white/10 focus-visible:outline-strip-foreground"
                    >
                      {/* What the folded lamps are, by their bulbs: never a stateless count. */}
                      <span aria-hidden="true" className="flex -space-x-1">
                        {hiddenTones.map((tone) => {
                          const Bulb = BULB_ICON[tone];
                          return (
                            <span
                              key={tone}
                              className={cn(
                                "flex size-5 items-center justify-center rounded-full ring-2 ring-strip",
                                tone === "waiting" && "bg-attention text-attention-foreground",
                                tone === "running" && "bg-primary text-primary-foreground",
                                tone === "stopped" && "bg-destructive text-destructive-foreground",
                              )}
                            >
                              <Bulb size={12} strokeWidth={2.25} />
                            </span>
                          );
                        })}
                      </span>
                      {`+${hidden} more`}
                      <ChevronRight aria-hidden="true" size={16} className="text-strip-muted-foreground" />
                    </button>
                  </TooltipTrigger>
                  <TooltipContent side="bottom" className="flex-col items-start gap-0.5">
                    <span className="font-semibold">{`${hidden} more: ${hiddenTones.map((tone) => TONE_WORD[tone]).join(", ")}`}</span>
                    <span>{`Opens ${hiddenTones.includes("waiting") ? "Waiting on you" : "All agents"}`}</span>
                  </TooltipContent>
                </Tooltip>
              </div>
            )}
          </>
        )}
      </div>
      {projectId && <AutopilotStripBlock projectId={projectId} {...(projectName ? { projectName } : {})} />}
      <Button
        variant="ghost"
        aria-label="Open All agents"
        onClick={() => setFleetSurface({ view: "fleet" })}
        className="h-9 border-white/15 text-strip-foreground duration-(--duration-feedback) hover:bg-white/10 hover:text-strip-foreground focus-visible:outline-strip-foreground"
      >
        <Activity aria-hidden="true" />
        All agents
      </Button>
    </section>
  );
}
