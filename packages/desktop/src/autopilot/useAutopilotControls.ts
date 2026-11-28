import { useMutation, useQueryClient } from "@tanstack/react-query";
import { epicAutopilotWithdraw, projectAutopilotPause, projectAutopilotResume } from "../adapters/tauri";
import { notify } from "@/lib/notify";
import { autopilotBandQueryKey } from "../fleet/useFleet";

/** The error's own message, for the toast's line. */
function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Pause or Resume Autopilot in a project (decision #2094): Pause starts nothing new and forms no Batch, and
 * the work in flight finishes. The core emits `board:changed`, which re-reads the band; the toast says what
 * the click did.
 */
export function useAutopilotPause(projectId: string, projectName?: string) {
  const queryClient = useQueryClient();
  const where = projectName ? ` in ${projectName}` : "";
  const pause = useMutation({
    mutationFn: () => projectAutopilotPause(projectId),
    onSuccess: () => {
      notify.success(`Autopilot paused${where}`, { description: "Nothing new starts. Work in flight finishes." });
      void queryClient.invalidateQueries({ queryKey: autopilotBandQueryKey(projectId) });
    },
    onError: (error) => notify.error("Couldn't pause Autopilot", { description: messageOf(error) }),
  });
  const resume = useMutation({
    mutationFn: () => projectAutopilotResume(projectId),
    onSuccess: () => {
      notify.success(`Autopilot resumed${where}`);
      void queryClient.invalidateQueries({ queryKey: autopilotBandQueryKey(projectId) });
    },
    onError: (error) => notify.error("Couldn't resume Autopilot", { description: messageOf(error) }),
  });
  return { pause, resume };
}

/** Withdraw an Epic's grant: no new Story of it starts, and what runs finishes its Story. */
export function useWithdrawAutopilot(projectId: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (epic: { id: string; key: string }) => epicAutopilotWithdraw(epic.id),
    onSuccess: (_result, epic) => {
      notify.success(`Autopilot withdrawn from ${epic.key}`, {
        description: "Running work finishes and then waits In review. Nothing new starts.",
      });
      void queryClient.invalidateQueries({ queryKey: autopilotBandQueryKey(projectId) });
    },
    onError: (error, epic) =>
      notify.error(`Couldn't withdraw Autopilot from ${epic.key}`, { description: messageOf(error) }),
  });
}
