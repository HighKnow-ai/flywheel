/**
 * The Issue mirror of a project (ADR 0049, issue #2118), a dialog opened from the project's menu in the rail
 * ("Issue mirror…"). On, the project's accepted Epics and Stories are copied to GitHub as issues, and issues opened
 * there come back as Proposals. Off, which is the default, the mirror writes and reads nothing.
 *
 * The core is the one authority: it refuses a repository that is not owner/name and a login with other
 * characters, and its sentence is shown as it stands with the draft kept.
 */
import { useId, useState, type FormEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { GitPullRequestArrow } from "lucide-react";
import {
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Field,
  FieldDescription,
  FieldLabel,
  Input,
  Label,
} from "@highknow/design";
import { projectMirrorGet, projectMirrorSet, type ProjectMirrorDto } from "../adapters/tauri";
import type { Project } from "../board/useBoardQuery";
import { errorText } from "../board/StoryControls";
import { notify } from "../lib/notify";
import { Button } from "@/components/Button";

export function mirrorSettingsQueryKey(projectId: string) {
  return ["projects", projectId, "mirror"] as const;
}

/** The dialog, open while `project` is set. Each opening starts from the project's stored setting. */
export function MirrorSettingsDialog({ project, onClose }: { project: Project | null; onClose: () => void }) {
  return (
    <Dialog open={project !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-lg">
        {project !== null && <MirrorForm key={project.id} project={project} onDone={onClose} />}
      </DialogContent>
    </Dialog>
  );
}

function MirrorForm({ project, onDone }: { project: Project; onDone: () => void }) {
  const query = useQuery({
    queryKey: mirrorSettingsQueryKey(project.id),
    queryFn: () => projectMirrorGet(project.id),
    gcTime: 0,
  });
  if (query.data === undefined) {
    return (
      <DialogHeader>
        <DialogTitle className="text-section font-semibold wrap-anywhere">{`Issue mirror for ${project.name}`}</DialogTitle>
        <DialogDescription>
          {query.isError ? errorText(query.error) : "Reading the project's mirror setting."}
        </DialogDescription>
      </DialogHeader>
    );
  }
  return <MirrorFields project={project} stored={query.data} onDone={onDone} />;
}

function loginsOf(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map((login) => login.trim())
    .filter((login) => login !== "");
}

function MirrorFields({ project, stored, onDone }: { project: Project; stored: ProjectMirrorDto; onDone: () => void }) {
  const queryClient = useQueryClient();
  const [enabled, setEnabled] = useState(stored.enabled);
  const [repo, setRepo] = useState(stored.repo ?? "");
  const [logins, setLogins] = useState(stored.automationLogins.join(", "));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const errorId = useId();

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await projectMirrorSet(project.id, {
        enabled,
        repo: repo.trim() === "" ? null : repo.trim(),
        automationLogins: loginsOf(logins),
      });
      void queryClient.invalidateQueries({ queryKey: ["projects"] });
      notify.success(`Issue mirror ${enabled ? "on" : "off"} for ${project.name}`);
      onDone();
    } catch (err) {
      setError(errorText(err));
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle className="text-section font-semibold wrap-anywhere">{`Issue mirror for ${project.name}`}</DialogTitle>
        <DialogDescription>
          Copies accepted Epics and Stories to GitHub as issues, and files what changes there as Proposals. Off, it
          writes and reads nothing.
        </DialogDescription>
      </DialogHeader>
      <span className="flex items-center gap-2">
        <Checkbox
          id={`${id}-on`}
          checked={enabled}
          onCheckedChange={(next) => setEnabled(next === true)}
          disabled={busy}
        />
        <Label htmlFor={`${id}-on`} className="text-small font-semibold">
          Mirror to GitHub
        </Label>
      </span>
      <Field>
        <FieldLabel htmlFor={`${id}-repo`}>Repository</FieldLabel>
        <Input
          id={`${id}-repo`}
          value={repo}
          onChange={(e) => {
            setRepo(e.target.value);
            setError(null);
          }}
          placeholder="owner/name"
          autoComplete="off"
          spellCheck={false}
          className="font-mono"
          disabled={busy}
          aria-describedby={error !== null ? errorId : undefined}
        />
        <FieldDescription>Leave it empty for the repository the `origin` remote names.</FieldDescription>
      </Field>
      <Field>
        <FieldLabel htmlFor={`${id}-logins`}>Automation logins</FieldLabel>
        <Input
          id={`${id}-logins`}
          value={logins}
          onChange={(e) => {
            setLogins(e.target.value);
            setError(null);
          }}
          autoComplete="off"
          spellCheck={false}
          className="font-mono"
          disabled={busy}
        />
        <FieldDescription>
          GitHub logins of your own automation, separated by commas. An issue they open is trusted as yours is.
        </FieldDescription>
      </Field>
      {error && (
        <p id={errorId} role="alert" className="m-0 text-small text-destructive-text">
          {error}
        </p>
      )}
      <DialogFooter className="mx-0 mb-0 items-center">
        <DialogClose asChild>
          <Button type="button" variant="outline">
            Cancel
          </Button>
        </DialogClose>
        <Button type="submit" disabled={busy} loading={busy}>
          <GitPullRequestArrow aria-hidden="true" />
          Save
        </Button>
      </DialogFooter>
    </form>
  );
}
