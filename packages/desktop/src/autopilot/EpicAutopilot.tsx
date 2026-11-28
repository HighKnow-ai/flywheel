/**
 * An Epic row's Autopilot control (decision #2094, issue #2116): "Autopilot on" while the Epic's grant is live,
 * and Withdraw. Withdraw asks first, because it is a decision about running work: no new Story of the Epic
 * starts, its sessions finish their Story (which then waits In review), its Batched Stories leave the Batch,
 * and a Batch already at the Merge gate finishes its run. Autopilot's badge is a kind, not a state, so it is
 * an outline pill, never yellow.
 */
import { useState } from "react";
import { Bot, Undo2 } from "lucide-react";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@highknow/design";
import { Badge } from "@/components/Badge";
import { Button } from "@/components/Button";
import { useAutopilotBand } from "../fleet/useFleet";
import { useWithdrawAutopilot } from "./useAutopilotControls";

export function EpicAutopilot({
  projectId,
  epic,
}: {
  projectId: string;
  epic: { id: string; key: string; title: string };
}) {
  const band = useAutopilotBand(projectId).data;
  const withdraw = useWithdrawAutopilot(projectId);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!band?.epics.some((granted) => granted.epicId === epic.id)) return null;
  const name = `${epic.key} ${epic.title}`;

  function confirm() {
    setError(null);
    withdraw.mutate(epic, {
      onSuccess: () => setOpen(false),
      onError: (err) => setError(err instanceof Error ? err.message : String(err)),
    });
  }

  return (
    <span data-slot="epic-autopilot" className="flex min-w-0 items-center gap-1">
      <Badge variant="outline" className="shrink-0">
        <Bot aria-hidden="true" />
        Autopilot on
      </Badge>
      <Button
        variant="ghost"
        size="xs"
        aria-label={`Withdraw Autopilot from ${name}`}
        aria-haspopup="dialog"
        onClick={() => {
          setError(null);
          setOpen(true);
        }}
        className="shrink-0"
      >
        <Undo2 aria-hidden="true" />
        Withdraw
      </Button>
      <AlertDialog open={open} onOpenChange={(next) => !withdraw.isPending && setOpen(next)}>
        <AlertDialogContent className="data-[size=default]:sm:max-w-lg">
          <AlertDialogHeader className="w-full">
            <AlertDialogTitle className="text-section font-semibold text-balance">
              {`Withdraw Autopilot from ${epic.title}?`}
            </AlertDialogTitle>
            <AlertDialogDescription asChild>
              <div className="flex w-full flex-col gap-2 text-left text-pretty">
                <p className="m-0 text-body text-foreground">
                  No new Story of this Epic starts. Nothing is thrown away.
                </p>
                <ul className="m-0 list-disc pl-5 text-body text-muted-foreground">
                  <li>A running session finishes its Story, which then waits In review for you.</li>
                  <li>A Story in the forming Batch leaves it and waits In review too.</li>
                  <li>A Batch already at the Merge gate finishes its run.</li>
                </ul>
              </div>
            </AlertDialogDescription>
          </AlertDialogHeader>
          {error && (
            <p role="alert" className="m-0 text-small break-words text-destructive-text">
              {error}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={withdraw.isPending}>Keep Autopilot on</AlertDialogCancel>
            <Button variant="destructive" loading={withdraw.isPending} onClick={confirm}>
              Withdraw Autopilot
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </span>
  );
}
