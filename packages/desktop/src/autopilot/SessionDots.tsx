import { cn } from "@highknow/design";

/** One dot per session slot, filled while a session runs: "2 of 4" at a glance. On the dark strip the empty
 * dots take the strip's own line. */
export function SessionDots({ used, cap, onStrip = false }: { used: number; cap: number; onStrip?: boolean }) {
  return (
    <span aria-hidden="true" data-session-dots="" className="inline-flex items-center gap-1">
      {Array.from({ length: cap }, (_, i) => (
        <span
          key={i}
          className={cn(
            "size-2.5 rounded-full border",
            i < used ? "border-primary bg-primary" : onStrip ? "border-white/30" : "border-input",
          )}
        />
      ))}
    </span>
  );
}
