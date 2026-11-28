/**
 * A stub `gh` that plays a forge for Autopilot's Landings (#2115, ADR 0051 and 0052): it answers for each
 * landing branch on its own, and the core finds it through `FLYWHEEL_FORGE_PATH` as it finds the stub of
 * `forge-stub.ts`.
 *
 * - `pr create` opens a request for its `--head` branch, `pr close` closes it.
 * - A request merges at its first read: auto-merge needs a green gate, and the gate is green when no file
 *   of the red list is on the branch. A branch that holds one stays open with its `gate` check failed,
 *   and the stub's check-run annotation is the gate's verdict naming that file (`failing_paths`).
 * - `red-files`: one path a line. The flow writes it to make the gate fail on the Story that wrote the file.
 * - `calls`: one line for each call.
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const GH = String.raw`#!/bin/sh
dir=$(dirname "$0")
echo "$@" >> "$dir/calls"
slug() { printf '%s' "$1" | tr '/' '_'; }
red() {
  [ -s "$dir/red-files" ] || return 1
  git ls-tree -r --name-only "$1" 2>/dev/null | grep -qxFf "$dir/red-files"
}
case "$1 $2" in
  "auth status") exit 0 ;;
  "pr create")
    while [ $# -gt 0 ]; do [ "$1" = "--head" ] && head="$2"; shift; done
    n=$(( $(cat "$dir/count" 2>/dev/null || echo 0) + 1 )); echo $n > "$dir/count"
    mkdir -p "$dir/pr"; echo OPEN > "$dir/pr/$(slug "$head")"
    echo "https://github.com/acme/threadfin/pull/$n" ;;
  "pr close") echo CLOSED > "$dir/pr/$(slug "$3")" ;;
  "pr merge") exit 0 ;;
  "pr view")
    branch="$3"
    if [ ! -f "$dir/pr/$(slug "$branch")" ]; then echo 'no pull requests found for branch' >&2; exit 1; fi
    state=$(cat "$dir/pr/$(slug "$branch")")
    if [ "$state" = OPEN ] && ! red "$branch"; then state=MERGED; fi
    case "$5" in
      state,url,mergeCommit) printf '{"state":"%s","url":"https://github.com/acme/threadfin/pull/1"}\n' "$state" ;;
      statusCheckRollup)
        if red "$branch"; then printf '{"statusCheckRollup":[{"name":"gate","status":"COMPLETED","conclusion":"FAILURE"}]}\n'
        else printf '{"statusCheckRollup":[{"name":"gate","status":"COMPLETED","conclusion":"SUCCESS"}]}\n'; fi ;;
      headRefOid) printf '{"headRefOid":"%s"}\n' "$(git rev-parse "$branch")" ;;
    esac ;;
  "api repos/{owner}/{repo}/commits/"*) printf '{"check_runs":[{"id":1}]}\n' ;;
  "api repos/{owner}/{repo}/check-runs/1/annotations"*)
    printf '[{"title":"gate-verdict","message":"{\\"v\\":1,\\"result\\":\\"failed\\",\\"class\\":\\"code\\",\\"failing_paths\\":[\\"%s\\"]}"}]\n' "$(cat "$dir/failing-path" 2>/dev/null)" ;;
esac
`;

export interface AutopilotForge {
  dir: string;
  calls(): string[];
  /** The gate fails for the branch that holds this file, and its verdict names it. */
  failGateOn(file: string): void;
  remove(): void;
}

export function makeAutopilotForge(): AutopilotForge {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "flywheel-forge-")));
  fs.writeFileSync(path.join(dir, "gh"), GH, { mode: 0o755 });
  return {
    dir,
    calls: () => {
      try {
        return fs.readFileSync(path.join(dir, "calls"), "utf8").split("\n").filter(Boolean);
      } catch {
        return [];
      }
    },
    failGateOn: (file) => {
      fs.writeFileSync(path.join(dir, "red-files"), `${file}\n`);
      fs.writeFileSync(path.join(dir, "failing-path"), file);
    },
    remove: () => fs.rmSync(dir, { recursive: true, force: true }),
  };
}
