/**
 * The assumptions of an Epic Proposal (#2117): each two-way question unattended Shaping answered with its own
 * recommendation. The Developer reads them before Accept; a Send back with a note is how one is changed.
 */
import type { AssumptionDto } from "../adapters/tauri";

export function Assumptions({ assumptions }: { assumptions: AssumptionDto[] }) {
  if (assumptions.length === 0) return null;
  return (
    <section aria-label="Assumptions" className="grid gap-2">
      <h3 className="m-0 text-section">
        {assumptions.length === 1 ? "1 assumption" : `${assumptions.length} assumptions`} Shaping made
      </h3>
      <p className="m-0 text-small text-muted-foreground">
        Shaping answered these questions itself, with its recommendation. Send the Epic back with a note to change one.
      </p>
      <ol className="m-0 grid list-none gap-2 p-0">
        {assumptions.map((a) => (
          <li key={a.questionId} className="grid gap-0.5 rounded-lg border border-border bg-card p-3">
            <p className="m-0 text-body font-semibold">{a.title}</p>
            <p className="m-0 text-small text-muted-foreground">{a.question}</p>
            <p className="m-0 text-body">
              Assumed: <span className="font-semibold">{a.answer}</span>
            </p>
            <p className="m-0 text-small text-muted-foreground">Because {a.because}</p>
          </li>
        ))}
      </ol>
    </section>
  );
}
