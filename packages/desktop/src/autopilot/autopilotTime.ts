import { useEffect, useState } from "react";

/** One clock for the Autopilot views: "closes in" and the gate's progress move without a read. */
export function useNow(everyMs = 30_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(id);
  }, [everyMs]);
  return now;
}

const MINUTE = 60_000;

/** Whole minutes from `now` to `at`, rounded up and never below zero. */
export function minutesUntil(at: string, now: number): number {
  const time = Date.parse(at);
  return Number.isNaN(time) ? 0 : Math.max(0, Math.ceil((time - now) / MINUTE));
}

/** Whole minutes from `since` to `now`, never below zero. */
export function minutesSince(since: string, now: number): number {
  const time = Date.parse(since);
  return Number.isNaN(time) ? 0 : Math.max(0, Math.floor((now - time) / MINUTE));
}

/** "closes in 6 min", or "closing now" once the time is up. */
export function closesInWords(closesAt: string, now: number): string {
  const minutes = minutesUntil(closesAt, now);
  return minutes === 0 ? "closing now" : `closes in ${minutes} min`;
}

/** How far the gate has got against its expected time, as a share between 0 and 100. */
export function gateShare(startedAt: string, expectedMinutes: number, now: number): number {
  if (expectedMinutes <= 0) return 0;
  return Math.min(100, Math.round((minutesSince(startedAt, now) / expectedMinutes) * 100));
}
