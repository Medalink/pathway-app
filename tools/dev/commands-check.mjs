import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const REPO = path.resolve(import.meta.dirname, "../..");

export const defaultCli = () => path.join(REPO, "target", "debug", process.platform === "win32" ? "wayofexile.exe" : "wayofexile");

export function appCommands() {
  const source = fs.readFileSync(path.join(REPO, "app", "src", "main.rs"), "utf8");
  const block = /generate_handler!\[([\s\S]*?)\]/.exec(source)?.[1];
  if (!block) throw new Error("app/src/main.rs has no generate_handler![...] list to compare against");
  return block.split(",").map((entry) => entry.trim().split("::").pop()).filter(Boolean);
}

export function devHostCommands(cli) {
  const run = spawnSync(cli, ["ipc", "--list"], { encoding: "utf8", windowsHide: true, timeout: 30_000 });
  if (run.status !== 0) throw new Error(`${cli} ipc --list failed: ${run.stderr || run.error}`);
  const { handled, desktopOnly } = JSON.parse(run.stdout);
  return { handled, desktopOnly };
}

export function commandDrift(cli = defaultCli()) {
  const app = appCommands();
  const { handled, desktopOnly } = devHostCommands(cli);
  const known = new Set([...handled, ...desktopOnly]);
  const missing = app.filter((name) => !known.has(name));
  const stale = [...known].filter((name) => !app.includes(name));
  return { app, handled, desktopOnly, missing, stale };
}

export function driftProblems({ missing, stale }) {
  const problems = [];
  if (missing.length) {
    problems.push(`the dev host does not know ${missing.join(", ")}: add each to the commands! table in crates/wayofexile/src/ipc.rs (Plain or Snapshot when it is a Workspace call, Desktop when it needs the desktop shell), then run cargo build -p wayofexile`);
  }
  if (stale.length) {
    problems.push(`the dev host answers ${stale.join(", ")} but app/src/main.rs no longer registers it: remove it from the commands! table in crates/wayofexile/src/ipc.rs`);
  }
  return problems;
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  const cli = process.argv[2] ?? defaultCli();
  if (!fs.existsSync(cli)) {
    process.stderr.write(`${cli} is missing: run \`cargo build -p wayofexile --locked\` or pass the path as the first argument\n`);
    process.exit(2);
  }
  const drift = commandDrift(cli);
  const problems = driftProblems(drift);
  if (problems.length) {
    process.stderr.write(`${problems.join("\n")}\n`);
    process.exit(1);
  }
  process.stdout.write(`dev host covers all ${drift.app.length} app commands (${drift.handled.length} real, ${drift.desktopOnly.length} desktop-only)\n`);
}
