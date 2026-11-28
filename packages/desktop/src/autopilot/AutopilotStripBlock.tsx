/**
 * The andon strip's Autopilot block (decision #2094, issue #2116), at the right end of the strip: session dots
 * against the cap, the Batch at the Merge gate with its progress, and Pause or Resume for the project. It answers
 * "is Autopilot healthy?" on every screen; the band answers "what runs and what is batched?" on the board.
 * Each Autopilot session still has its own lamp. A paused project says "Paused". Never yellow.
 */
import { Bot, Pause, Play } from "lucide-react";
import { Button } from "@/components/Button";
import { useAutopilotBand } from "../fleet/useFleet";
import { bandIsEmpty } from "./AutopilotBand";
import { gateShare, minutesSince, useNow } from "./autopilotTime";
import { SessionDots } from "./SessionDots";
import { useAutopilotPause } from "./useAutopilotControls";

export function AutopilotStripBlock({ projectId, projectName }: { projectId: string; projectName?: string }) {
  const band = useAutopilotBand(projectId).data;
  const now = useNow();
  const { pause, resume } = useAutopilotPause(projectId, projectName);
  if (!band || bandIsEmpty(band)) return null;
  const gate = band.gate;
  const share = gate ? gateShare(gate.startedAt, gate.expectedMinutes, now) : 0;
  const toggling = pause.isPending || resume.isPending;

  return (
    <section
      aria-label="Autopilot"
      data-autopilot-strip=""
      className="flex h-13 shrink-0 items-center gap-3 rounded-lg border border-white/10 bg-lamp px-3 text-strip-foreground"
    >
      <Bot aria-hidden="true" size={16} className="shrink-0 text-strip-muted-foreground" />
      <span className="flex flex-col gap-1">
        <span className="flex items-center gap-2 text-meta">
          <span className="font-condensed tracking-[0.06em] text-strip-muted-foreground uppercase">Autopilot</span>
          <SessionDots used={band.running.length} cap={band.sessionCap} onStrip />
          <span className="tabular-nums" aria-label={`${band.running.length} of ${band.sessionCap} sessions`}>
            {`${band.running.length}/${band.sessionCap}`}
          </span>
          {band.paused && <span className="font-semibold">Paused</span>}
        </span>
        <span className="flex items-center gap-2 text-meta text-strip-muted-foreground">
          {gate ? (
            <>
              {gate.state === "held" ? "Batch held" : "Batch at the gate"}
              <span
                role="progressbar"
                aria-label="Merge gate progress"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={share}
                className="inline-block h-1.5 w-20 overflow-hidden rounded-full bg-white/15"
              >
                <span className="block h-full bg-primary" style={{ width: `${share}%` }} />
              </span>
              <span className="tabular-nums">{`${minutesSince(gate.startedAt, now)}m`}</span>
            </>
          ) : (
            "No Batch at the gate"
          )}
        </span>
      </span>
      {band.paused ? (
        <Button
          size="xs"
          variant="ghost"
          loading={toggling}
          onClick={() => resume.mutate()}
          className="text-strip-foreground hover:bg-white/10 hover:text-strip-foreground focus-visible:outline-strip-foreground"
        >
          <Play aria-hidden="true" />
          Resume
        </Button>
      ) : (
        <Button
          size="xs"
          variant="ghost"
          loading={toggling}
          onClick={() => pause.mutate()}
          className="text-strip-foreground hover:bg-white/10 hover:text-strip-foreground focus-visible:outline-strip-foreground"
        >
          <Pause aria-hidden="true" />
          Pause
        </Button>
      )}
    </section>
  );
}
