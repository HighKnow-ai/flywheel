/**
 * The onboarding report of a project (issue #2119, decision #2092), a dialog opened from the project's menu in
 * the rail ("Onboard…"). The report is a dry run: it shows what onboarding would find and apply and writes
 * nothing. Accept is the Developer's one act, and the core applies what this report listed and nothing else.
 * Cancel closes the dialog and changes nothing.
 */
import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ClipboardCheck } from "lucide-react";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@highknow/design";
import { onboardingAccept, onboardingReport, type OnboardingReportDto } from "../adapters/tauri";
import type { Project } from "../board/useBoardQuery";
import { errorText } from "../board/StoryControls";
import { notify } from "../lib/notify";
import { Button } from "@/components/Button";

export function onboardingQueryKey(projectId: string) {
  return ["projects", projectId, "onboarding"] as const;
}

export function OnboardingDialog({ project, onClose }: { project: Project | null; onClose: () => void }) {
  return (
    <Dialog open={project !== null} onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
        {project !== null && <OnboardingReport key={project.id} project={project} onDone={onClose} />}
      </DialogContent>
    </Dialog>
  );
}

function OnboardingReport({ project, onDone }: { project: Project; onDone: () => void }) {
  const query = useQuery({
    queryKey: onboardingQueryKey(project.id),
    queryFn: () => onboardingReport(project.id),
    gcTime: 0,
    staleTime: Infinity,
  });
  const title = `Onboard ${project.name}`;
  if (query.data === undefined) {
    return (
      <>
        <DialogHeader>
          <DialogTitle className="text-section font-semibold wrap-anywhere">{title}</DialogTitle>
          <DialogDescription>
            {query.isError ? errorText(query.error) : "Reading the project. Nothing is written yet."}
          </DialogDescription>
        </DialogHeader>
        <DialogFooter className="mx-0 mb-0">
          <Button type="button" variant="outline" onClick={onDone}>
            Cancel
          </Button>
        </DialogFooter>
      </>
    );
  }
  return <ReportBody project={project} title={title} report={query.data} onDone={onDone} />;
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-1">
      <h3 className="m-0 text-small font-semibold">{title}</h3>
      {children}
    </section>
  );
}

function ReportBody({
  project,
  title,
  report,
  onDone,
}: {
  project: Project;
  title: string;
  report: OnboardingReportDto;
  onDone: () => void;
}) {
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function accept() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const done = await onboardingAccept(project.id, report.digest);
      void queryClient.invalidateQueries({ queryKey: ["projects"] });
      notify.success(`Onboarded ${project.name}: ${done.summary}`);
      onDone();
    } catch (err) {
      setError(errorText(err));
      setBusy(false);
    }
  }

  const takeable = report.work.filter((w) => w.takeable);
  const refused = report.work.filter((w) => !w.takeable);
  return (
    <div className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle className="text-section font-semibold wrap-anywhere">{title}</DialogTitle>
        <DialogDescription>
          {report.nothingNew
            ? "Nothing changed since you accepted the last report."
            : "This is a dry run. Nothing is written until you accept, and accepting applies only what is listed here."}
        </DialogDescription>
      </DialogHeader>
      {report.folderNote !== null && <p className="m-0 text-small">{report.folderNote}</p>}
      <Section title="Adapter">
        {report.adapter.state === "absent" && <p className="m-0 text-small">The repository has no adapter file.</p>}
        {report.adapter.note !== null && <p className="m-0 text-small">{report.adapter.note}</p>}
        {report.adapter.refused !== null && (
          <p className="m-0 text-small text-destructive-text">{report.adapter.refused}</p>
        )}
        <ul className="m-0 list-none p-0 text-small">
          {report.adapter.selfTest.map((line) => (
            <li key={line.name}>{`${line.ok ? "Passed" : "Failed"}: ${line.name}, ${line.detail}`}</li>
          ))}
        </ul>
        {report.branch.note !== null && <p className="m-0 text-small">{report.branch.note}</p>}
        {report.branch.defaultBranch !== null && (
          <p className="m-0 text-small">{`The remote's default branch is ${report.branch.defaultBranch}.`}</p>
        )}
      </Section>
      <Section title="Sandbox policy">
        <ul className="m-0 list-none p-0 text-small">
          {report.sandbox.rows.map((row) => (
            <li key={`${row.session}-${row.mode}`}>
              {`${row.session} session, ${row.mode}: a tool call ${row.tool}, a question ${row.question}, a gated action ${row.gated}.`}
            </li>
          ))}
        </ul>
        <p className="m-0 text-small">{`${report.sandbox.standingRules} standing allow rules.`}</p>
      </Section>
      <Section title="Conventions">
        <ul className="m-0 list-none p-0 text-small">
          {report.conventions.lines.map((line) => (
            <li key={line.title}>{`${line.title}: ${line.enabled ? "on" : "off"}${line.pending ? " (new)" : ""}`}</li>
          ))}
        </ul>
        {report.conventions.adrFolder !== null && (
          <p className="m-0 text-small">{`${report.conventions.exemptAdrs} decisions are marked enforceable: false.`}</p>
        )}
      </Section>
      <Section title="Hooks">
        <p className="m-0 text-small">
          {report.hooks.pending
            ? `Found ${report.hooks.manager} (${report.hooks.location}). A prepare-only Story "${report.hooks.storyTitle}" would be created.`
            : `Found ${report.hooks.manager}. ${report.hooks.wired === null && report.hooks.note === null ? "The hook Story is already on the board." : "No hook Story is needed."}`}
        </p>
        {report.hooks.wired !== null && <p className="m-0 text-small">{report.hooks.wired}</p>}
        {report.hooks.note !== null && <p className="m-0 text-small">{report.hooks.note}</p>}
      </Section>
      <Section title="Shape check and Risk lanes">
        <p className="m-0 text-small">{`Autopilot could take ${takeable.length} of ${report.work.length} Stories.`}</p>
        <ul className="m-0 list-none p-0 text-small">
          {refused.map((w) => (
            <li key={w.key}>{`${w.key} ${w.title} (${w.lane}) would be refused: ${w.refusals.join(" ")}`}</li>
          ))}
        </ul>
      </Section>
      <Section title="Open issues">
        {report.issuesNote !== null && <p className="m-0 text-small">{report.issuesNote}</p>}
        <ul className="m-0 list-none p-0 text-small">
          {report.adoption.map((a) => (
            <li key={a.number}>{`#${a.number} ${a.title}: ${a.becomes}`}</li>
          ))}
        </ul>
        {report.adoption.length === 0 && report.issuesNote === null && (
          <p className="m-0 text-small">No open issue is left to adopt.</p>
        )}
      </Section>
      {error && (
        <p role="alert" className="m-0 text-small text-destructive-text">
          {error}
        </p>
      )}
      <DialogFooter className="mx-0 mb-0 items-center">
        <Button type="button" variant="outline" onClick={onDone} disabled={busy}>
          Cancel
        </Button>
        <Button type="button" onClick={() => void accept()} disabled={busy} loading={busy}>
          <ClipboardCheck aria-hidden="true" />
          Accept
        </Button>
      </DialogFooter>
    </div>
  );
}
