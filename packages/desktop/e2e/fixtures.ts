/**
 * `flow(...)`: one end-to-end test of a documented flow. It starts a headless core with a scripted
 * agent, hands the body a page already pointed at that core, and, when the body ends, checks the
 * trace the core recorded against the sequence diagram in the flow's doc (`--update` rewrites it).
 */
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test, type Page, type TestInfo } from "@playwright/test";
import { startCore, type AgentScript, type Core } from "./core";
import { checkFlow } from "./flow-doc";
import { removeScratch } from "./scratch";

export const FLOWS_DIR = path.resolve(import.meta.dirname, "..", "..", "..", "docs", "flows");

export interface FlowContext {
  page: Page;
  core: Core;
  /** Open the renderer on this test's core (the latest one, after a restart). */
  open(): Promise<void>;
  /**
   * Crash the core (SIGKILL, no exit step), end the agents it left, and start a new core on the same
   * scratch root: the app's cold start on a board a dead run left behind. Returns the new core. The
   * `core` of this context stays the first one; its trace file is the one trace of the whole flow.
   */
  crashAndRestart(): Promise<Core>;
  /** A full-page screenshot, saved with the test's artifacts. */
  shot(name: string): Promise<void>;
}

export interface FlowSpec {
  /** The doc in `docs/flows/` (or an absolute path) whose diagram this flow's trace must match. */
  doc: string;
  agentScript: AgentScript;
  /** `monorepo`: the project is the `flywheel/` folder of the scratch repository (issue #1600). */
  layout?: "monorepo";
  /** More environment for the core and the agent, for example `FLYWHEEL_FAKE_AWAIT_INTERRUPT: "1"`. */
  agentEnv?: Record<string, string>;
  /** The flow is expected to fail: only the harness's own tests set it. */
  expectFailure?: boolean;
  /** Runs before the trace is reset, so the board is seeded and none of it is part of the flow. */
  seed(core: Core): Promise<void>;
}

/** The spec file that calls `flow(...)`: the first stack frame in a `.spec.ts`, not this file. */
function callerSpec(): string {
  const frame = (new Error().stack ?? "").split("\n").find((l) => /\.spec\.ts/.test(l));
  const file = /(\/[^():]*\.spec\.ts)/.exec(frame ?? "")?.[1] ?? /file:\/\/([^:]*\.spec\.ts)/.exec(frame ?? "")?.[1];
  if (file === undefined)
    throw new Error("flow(...) must be called from a .spec.ts file, so its Tests row can be found");
  return file;
}

export function flow(title: string, spec: FlowSpec, body: (ctx: FlowContext) => Promise<void>): void {
  const specFile = callerSpec();
  test(title, async ({ page }, testInfo) => {
    // For the harness's own test that a diagram mismatch fails the flow.
    if (spec.expectFailure) test.fail();
    const core = await startCore({ agentScript: spec.agentScript, layout: spec.layout, env: spec.agentEnv });
    let current = core;
    // testInfo.status still reads "passed" inside the test's own finally, so the outcome is caught here.
    let failed = false;
    try {
      await spec.seed(core);
      await core.resetTrace();
      let shots = 0;
      await body({
        page,
        core,
        open: async () => {
          await page.goto(`/?flywheelCore=${current.port}&flywheelToken=${current.token}`);
        },
        crashAndRestart: async () => {
          await current.crash();
          current.killAgents();
          current = await startCore({
            agentScript: spec.agentScript,
            layout: spec.layout,
            env: spec.agentEnv,
            root: core.root,
          });
          return current;
        },
        shot: async (name) => {
          const file = testInfo.outputPath(`${String(++shots).padStart(2, "0")}-${name}.png`);
          await page.screenshot({ path: file, fullPage: true });
          await testInfo.attach(name, { path: file, contentType: "image/png" });
        },
      });
      await verifyTrace(core, spec.doc, specFile, testInfo);
    } catch (e) {
      failed = true;
      throw e;
    } finally {
      const asExpected = failed === Boolean(spec.expectFailure);
      await attachCoreArtifacts(current, testInfo, !asExpected);
      await current.stop();
      if (asExpected) {
        // A process that still writes must not fail a flow that passed: the folder stays, and the report
        // names what holds it (`scratch.ts`).
        const kept = await removeScratch(path.dirname(core.root));
        if (kept !== null) {
          console.warn(`flywheel e2e: ${kept}`);
          testInfo.annotations.push({ type: "scratch folder kept", description: kept });
        }
      }
    }
  });
}

/** Compare the core's trace to the doc's diagram, and say what is wrong in the test's own failure. */
async function verifyTrace(core: Core, doc: string, specFile: string, testInfo: TestInfo): Promise<void> {
  const file = path.resolve(FLOWS_DIR, doc);
  // The spec's own path from the `flywheel/` folder, as the doc's Tests table writes it.
  const spec = path
    .relative(path.resolve(FLOWS_DIR, "..", ".."), specFile)
    .split(path.sep)
    .join("/");
  const { failure, rewrote } = checkFlow(file, core.trace(), process.env.FLYWHEEL_E2E_UPDATE === "1", spec);
  if (rewrote) testInfo.annotations.push({ type: "flow doc rewritten", description: file });
  expect(failure, failure ?? "").toBeNull();
}

async function attachCoreArtifacts(core: Core, testInfo: TestInfo, unexpected: boolean): Promise<void> {
  await testInfo.attach("core-trace.jsonl", {
    body: JSON.stringify(core.trace(), null, 1),
    contentType: "application/json",
  });
  await testInfo.attach("core.log", { body: core.log(), contentType: "text/plain" });
  // The reporter cuts an attachment to one line, so a failing flow prints the core's last lines itself.
  if (unexpected) {
    const lines = core.log().split("\n").slice(-80);
    process.stdout.write(`${lines.map((line) => `core.log| ${line}`).join("\n")}\n`);
    process.stdout.write(boardDump(core.root));
  }
  // How long each step of the core's start took: a slow start that passed is read here too (issue #1743).
  await testInfo.attach("core-start.txt", { body: core.startReport(), contentType: "text/plain" });
}

/**
 * The board when the flow failed. The core logs almost nothing while it runs, so a stuck flow says why here: a
 * skip in the Run ledger names why Autopilot left a Story alone.
 */
function boardDump(root: string): string {
  const out: string[] = [];
  let db: DatabaseSync | undefined;
  try {
    db = new DatabaseSync(path.join(root, "app-data", "flywheel.db"), { readOnly: true });
    for (const [name, sql] of [
      ["stories", "SELECT key, state, updated_at FROM stories ORDER BY key"],
      [
        "sessions",
        "SELECT s.key, x.status, x.started_at, x.ended_at FROM sessions x JOIN stories s ON s.id = x.story_id ORDER BY x.started_at",
      ],
      [
        "run_ledger",
        "SELECT coalesce(s.key, r.subject_type || ':' || r.subject_id) AS subject, r.kind, r.verdict, r.evidence_ref, r.recorded_at FROM run_ledger r LEFT JOIN stories s ON s.id = r.subject_id ORDER BY r.recorded_at, r.id LIMIT 150",
      ],
      ["batches", "SELECT * FROM batches"],
      ["batch_stories", "SELECT * FROM batch_stories"],
      ["landings", "SELECT * FROM landings"],
    ] as const) {
      try {
        for (const row of db.prepare(sql).all()) out.push(`board| ${name} ${JSON.stringify(row)}`);
      } catch (e) {
        out.push(`board| ${name} not read: ${String(e)}`);
      }
    }
  } catch (e) {
    out.push(`board| the database was not opened: ${String(e)}`);
  } finally {
    db?.close();
  }
  return `${out.join("\n")}\n`;
}
