/**
 * The Autopilot band (decision #2094, issue #2116), above the roster: what Autopilot runs, what it has batched,
 * what waits at the Merge gate and what a red Batch sent back. One core read (`autopilot_band`), shared with the
 * strip's Autopilot block and each Epic row, so the three never disagree.
 *
 * - **Running**: the unattended sessions, "n of 4 sessions".
 * - **Batch forming**: its Stories, and when it closes (at its size, or when the wait is up).
 * - **Batch at the Merge gate**: its Stories and the gate's progress against the expected time.
 * - **Returned**: each Story a red Batch removed, "Correction n of 3", with the Correction's reason. A Returned
 *   Story is not a Needs you item: the correction loop is Autopilot's job.
 *
 * The band's head names the Epics Autopilot is on for, what landed today, and Pause or Resume for the project.
 * Autopilot never uses yellow: Running wears blue, the stages are neutral, each with its icon and word.
 * A project Autopilot has never touched draws no band.
 */
import { Bot, Pause, Play } from "lucide-react";
import type { AutopilotBandDto, BandStoryDto } from "../adapters/tauri";
import { StateBadge } from "../components/StateBadge";
import { Button } from "@/components/Button";
import { useAutopilotBand } from "../fleet/useFleet";
import { useUiStore } from "../state/uiStore";
import { closesInWords, gateShare, minutesSince, useNow } from "./autopilotTime";
import { useAutopilotPause } from "./useAutopilotControls";
import { SessionDots } from "./SessionDots";

/** Whether the band has anything to say. */
export function bandIsEmpty(band: AutopilotBandDto): boolean {
  return (
    !band.paused &&
    band.epics.length === 0 &&
    band.running.length === 0 &&
    band.forming === null &&
    band.gate === null &&
    band.returned.length === 0
  );
}

function StoryChip({ projectId, story, detail }: { projectId: string; story: BandStoryDto; detail?: string | null }) {
  const openStory = useUiStore((state) => state.openStory);
  return (
    <li className="min-w-0">
      <button
        type="button"
        aria-label={`Open Story ${story.key} ${story.title}`}
        onClick={() => openStory(projectId, story.storyId)}
        className="grid w-full min-w-0 gap-0.5 rounded-md border border-border bg-card px-2.5 py-1.5 text-left transition-colors duration-(--duration-feedback) hover:bg-secondary"
      >
        <span className="flex min-w-0 items-baseline gap-1.5">
          <span className="shrink-0 font-mono text-meta">{story.key}</span>
          <span className="truncate text-small font-semibold">{story.title}</span>
        </span>
        {detail && <span className="truncate text-meta text-muted-foreground">{detail}</span>}
      </button>
    </li>
  );
}

function BandRow({
  label,
  note,
  state,
  children,
}: {
  label: string;
  note?: React.ReactNode;
  state: string;
  children: React.ReactNode;
}) {
  return (
    <div data-band-row={state} className="grid gap-1.5 border-t border-border pt-3">
      <div className="flex flex-wrap items-center gap-2">
        <StateBadge state={state} label={label} />
        {note && <span className="text-meta text-muted-foreground tabular-nums">{note}</span>}
      </div>
      {children}
    </div>
  );
}

const CHIPS = "m-0 grid list-none gap-2 p-0 sm:grid-cols-2 2xl:grid-cols-4";

function GateProgress({ band, now }: { band: NonNullable<AutopilotBandDto["gate"]>; now: number }) {
  const share = gateShare(band.startedAt, band.expectedMinutes, now);
  const minutes = minutesSince(band.startedAt, now);
  return (
    <span className="inline-flex items-center gap-2">
      <span
        role="progressbar"
        aria-label="Merge gate progress"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={share}
        className="inline-block h-1.5 w-24 overflow-hidden rounded-full bg-secondary"
      >
        <span className="block h-full bg-primary" style={{ width: `${share}%` }} />
      </span>
      {`${minutes} of ~${band.expectedMinutes} min`}
    </span>
  );
}

export function AutopilotBand({ projectId, projectName }: { projectId: string; projectName?: string }) {
  const band = useAutopilotBand(projectId).data;
  const now = useNow();
  const { pause, resume } = useAutopilotPause(projectId, projectName);
  if (!band || bandIsEmpty(band)) return null;
  const toggling = pause.isPending || resume.isPending;
  const onFor = band.epics.map((epic) => epic.key).join(", ");

  return (
    <section
      aria-label="Autopilot"
      data-autopilot-band=""
      className="grid gap-3 rounded-lg border border-border bg-card p-4 shadow-card"
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
        <h2 className="m-0 inline-flex items-center gap-2 text-section font-semibold">
          <Bot aria-hidden="true" className="size-4" />
          Autopilot
        </h2>
        <span className="text-small text-muted-foreground">
          {band.paused ? "Paused" : onFor ? `on for ${onFor}` : "on for no Epic"}
        </span>
        <span className="inline-flex items-center gap-2 text-small">
          <SessionDots used={band.running.length} cap={band.sessionCap} />
          {`${band.running.length} of ${band.sessionCap} sessions`}
        </span>
        <span className="ml-auto text-meta text-muted-foreground">
          {`Landed today: ${band.landedToday.stories} ${band.landedToday.stories === 1 ? "Story" : "Stories"} in ${band.landedToday.batches} ${band.landedToday.batches === 1 ? "Batch" : "Batches"}`}
        </span>
        {band.paused ? (
          <Button size="xs" variant="outline" loading={toggling} onClick={() => resume.mutate()}>
            <Play aria-hidden="true" />
            Resume Autopilot
          </Button>
        ) : (
          <Button size="xs" variant="outline" loading={toggling} onClick={() => pause.mutate()}>
            <Pause aria-hidden="true" />
            Pause Autopilot
          </Button>
        )}
      </div>

      {band.running.length > 0 && (
        <BandRow state="running" label="Running" note={`${band.running.length} of ${band.sessionCap}`}>
          <ul aria-label="Running unattended" className={CHIPS}>
            {band.running.map((r) => (
              <StoryChip
                key={r.sessionId}
                projectId={projectId}
                story={r.story}
                detail={r.doingTaskTitle ?? `Running for ${minutesSince(r.startedAt, now)} min`}
              />
            ))}
          </ul>
        </BandRow>
      )}

      {band.forming && (
        <BandRow
          state="batched"
          label="Batch forming"
          note={`${band.forming.stories.length} of ${band.forming.size} Stories · ${closesInWords(band.forming.closesAt, now)}`}
        >
          <ul aria-label="Batch forming" className={CHIPS}>
            {band.forming.stories.map((story) => (
              <StoryChip key={story.storyId} projectId={projectId} story={story} />
            ))}
          </ul>
        </BandRow>
      )}

      {band.gate && (
        <BandRow
          state="at_gate"
          label={band.gate.state === "held" ? "Batch held at the Merge gate" : "Batch at the Merge gate"}
          note={<GateProgress band={band.gate} now={now} />}
        >
          {band.gate.gateReruns > 0 && (
            <span className="text-meta text-muted-foreground">
              {`Gate run again ${band.gate.gateReruns} ${band.gate.gateReruns === 1 ? "time" : "times"}`}
            </span>
          )}
          <ul aria-label="Batch at the Merge gate" className={CHIPS}>
            {band.gate.stories.map((story) => (
              <StoryChip key={story.storyId} projectId={projectId} story={story} />
            ))}
          </ul>
        </BandRow>
      )}

      {band.returned.length > 0 && (
        <BandRow state="returned" label="Returned" note="Autopilot handles these">
          <ul aria-label="Returned Stories" className={CHIPS}>
            {band.returned.map((r) => (
              <StoryChip
                key={r.story.storyId}
                projectId={projectId}
                story={r.story}
                detail={`Correction ${r.corrections} of ${r.of}${r.reason ? ` · ${r.reason}` : ""}`}
              />
            ))}
          </ul>
        </BandRow>
      )}
    </section>
  );
}
