/**
 * A Story's spend line and cap, set in Shaping (issue #2117). The line is what the Story should cost and
 * the cap is the most it may cost. The Developer sets both here, and accepting the Epic approves the cap:
 * a Story out of Shaping shows no control. A blank field clears that figure; the core refuses a line over
 * the cap and any figure out of range, and its words are shown as they stand.
 */
import { useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleDollarSign } from "lucide-react";
import { storySpendGet, storySpendSet, type StoryDto, type StorySpendDto } from "../adapters/tauri";
import { Button } from "@/components/Button";
import { Input, Label } from "@highknow/design";
import { errorText } from "./StoryControls";

/** The read of one Story's spend, keyed under the project so `board:changed` keeps it live. */
export function spendQueryKey(projectId: string, storyId: string) {
  return ["board", projectId, "spend", storyId] as const;
}

/** `null` for a blank field, `undefined` for text that is no amount. */
function amount(text: string): number | null | undefined {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  const value = Number(trimmed);
  return Number.isFinite(value) ? value : undefined;
}

export function SpendPanel({ projectId, story }: { projectId: string; story: StoryDto }) {
  const shaping = story.state === "shaping";
  const query = useQuery({
    queryKey: spendQueryKey(projectId, story.id),
    queryFn: () => storySpendGet(story.id),
    enabled: shaping,
  });
  if (!shaping || !query.data) return null;
  return (
    <SpendForm
      key={`${query.data.lineUsd}/${query.data.capUsd}`}
      story={story}
      projectId={projectId}
      spend={query.data}
    />
  );
}

function SpendForm({ projectId, story, spend }: { projectId: string; story: StoryDto; spend: StorySpendDto }) {
  const queryClient = useQueryClient();
  const [lineText, setLineText] = useState(spend.lineUsd === null ? "" : String(spend.lineUsd));
  const [capText, setCapText] = useState(spend.capUsd === null ? "" : String(spend.capUsd));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function save(event: FormEvent) {
    event.preventDefault();
    const line = amount(lineText);
    const cap = amount(capText);
    if (line === undefined || cap === undefined) {
      setError("Enter each figure as a dollar amount, or leave it blank.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await storySpendSet(story.id, line, cap);
      await queryClient.invalidateQueries({ queryKey: spendQueryKey(projectId, story.id) });
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      aria-label="Spend"
      className="flex flex-col gap-2 rounded-lg border border-border bg-card px-5 py-4 shadow-card"
    >
      <div className="flex items-center gap-3">
        <CircleDollarSign aria-hidden="true" size={16} />
        <h2 className="m-0 text-section font-semibold">Spend</h2>
      </div>
      <p className="m-0 text-small text-muted-foreground">
        {`The line is what ${story.key} should cost. The cap is the most it may cost: a session that passes it parks the Story. Accepting the Epic approves the cap.`}
      </p>
      <form className="flex flex-wrap items-end gap-3" onSubmit={(event) => void save(event)}>
        <Label className="flex flex-col items-stretch gap-1.5 text-small">
          Spend line in dollars
          <Input inputMode="decimal" value={lineText} onChange={(e) => setLineText(e.target.value)} />
        </Label>
        <Label className="flex flex-col items-stretch gap-1.5 text-small">
          Spend cap in dollars
          <Input inputMode="decimal" value={capText} onChange={(e) => setCapText(e.target.value)} />
        </Label>
        <Button type="submit" variant="outline" size="sm" loading={busy} aria-label={`Save spend for ${story.key}`}>
          Save spend
        </Button>
      </form>
      {error && (
        <p role="alert" className="m-0 text-small text-destructive-text">
          {error}
        </p>
      )}
    </section>
  );
}
