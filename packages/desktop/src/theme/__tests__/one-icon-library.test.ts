import { describe, expect, it } from "vitest";
import { DESKTOP, text } from "./stylesheets";

type Lock = { packages: Record<string, { version?: string; dependencies?: Record<string, string> }> };

const lock = JSON.parse(text(`${DESKTOP}package-lock.json`)) as Lock;

describe("one icon library", () => {
  it("holds exactly one lucide-react in the tree", () => {
    const copies = Object.keys(lock.packages).filter((path) => path.endsWith("node_modules/lucide-react"));
    const designPin = lock.packages["node_modules/@highknow/design"]?.dependencies?.["lucide-react"];
    expect(
      copies,
      `The tree holds ${copies.length} copies of lucide-react (${copies.join(", ")}). ` +
        `@highknow/design depends on lucide-react ${designPin}: set Flywheel's own lucide-react to ${designPin} ` +
        `in the same change that bumps @highknow/design, so the tree keeps one copy.`,
    ).toEqual(["node_modules/lucide-react"]);
  });
});
