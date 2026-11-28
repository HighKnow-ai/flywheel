import { describe, expect, it } from "vitest";
import coreSource from "../../../core/src/query/needs_you_kinds.rs?raw";
import { NEEDS_YOU_KINDS } from "./needsYouKinds";

/** The core's table, read from its source: the one place a kind's rank and label are written. */
function coreTable(): Record<string, { rank: number; label: string }> {
  const rows = [...coreSource.matchAll(/name: "(\w+)",\s*rank: (\d+),\s*label: "([^"]+)"/g)];
  return Object.fromEntries(rows.map((m) => [m[1]!, { rank: Number(m[2]), label: m[3]! }]));
}

describe("the fixtures' Needs-you kinds", () => {
  it("are the core's table, row for row", () => {
    expect(NEEDS_YOU_KINDS).toEqual(coreTable());
  });
});
