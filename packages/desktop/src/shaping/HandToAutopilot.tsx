/**
 * The Developer's one act to start unattended Shaping (#2117, ADR 55): hand Stages 2 and 3 of an Epic to
 * Autopilot, once Ideation closed Stage 1. The Epic comes back as an Epic Proposal.
 */
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Bot } from "lucide-react";
import { epicHandToAutopilot } from "../adapters/tauri";
import { errorText } from "../board/StoryControls";
import { Button } from "@/components/Button";

export function HandToAutopilot({ projectId, epicId }: { projectId: string; epicId: string }) {
  const queryClient = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const hand = useMutation({
    mutationFn: () => epicHandToAutopilot(epicId),
    onSuccess: async () => {
      setError(null);
      await queryClient.invalidateQueries({ queryKey: ["board", projectId] });
    },
    onError: (e) => setError(errorText(e)),
  });
  if (hand.isSuccess) return <span className="text-small text-muted-foreground">Handed to Autopilot</span>;
  return (
    <span className="inline-flex items-center gap-2">
      {error && (
        <span role="alert" className="text-small text-destructive-text">
          {error}
        </span>
      )}
      <Button variant="outline" size="sm" loading={hand.isPending} onClick={() => hand.mutate()}>
        <Bot aria-hidden="true" />
        Hand to Autopilot
      </Button>
    </span>
  );
}
