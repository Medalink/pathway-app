import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const report = args.includes("--report");
const days = Number(args[args.indexOf("--days") + 1] || 7) || 7;
const cutoff = Date.now() - days * 86400e3;
const cacheDir = process.env.DEPS_AGE_CACHE || path.join(os.tmpdir(), "deps-age");
fs.mkdirSync(cacheDir, { recursive: true });

function locked() {
  const out = new Map();
  const text = fs.readFileSync(path.join(root, "Cargo.lock"), "utf8");
  for (const block of text.split("[[package]]").slice(1)) {
    const name = /^name = "(.+)"$/m.exec(block)?.[1];
    const version = /^version = "(.+)"$/m.exec(block)?.[1];
    const source = /^source = "(.+)"$/m.exec(block)?.[1];
    if (!name || !version || !source?.startsWith("registry+")) continue;
    if (!out.has(name)) out.set(name, new Set());
    out.get(name).add(version);
  }
  return out;
}

let lastRequest = 0;
async function fetchVersions(name) {
  const wait = lastRequest + 1000 - Date.now();
  if (wait > 0) await new Promise((r) => setTimeout(r, wait));
  lastRequest = Date.now();
  const res = await fetch(`https://crates.io/api/v1/crates/${name}`, {
    headers: { "User-Agent": "wayofexile-deps-age-check" },
  });
  if (!res.ok) throw new Error(`crates.io answered ${res.status} for ${name}`);
  const data = await res.json();
  return data.versions.map((v) => ({ num: v.num, at: v.created_at, yanked: v.yanked }));
}

async function versionsOf(name, need) {
  const file = path.join(cacheDir, `${name}.json`);
  let cached = null;
  try {
    cached = JSON.parse(fs.readFileSync(file, "utf8"));
  } catch {}
  const fresh = cached && Date.now() - fs.statSync(file).mtimeMs < 86400e3;
  const complete = cached && [...need].every((v) => cached.some((c) => c.num === v));
  if (complete && (!report || fresh)) return cached;
  const got = await fetchVersions(name);
  fs.writeFileSync(file, JSON.stringify(got));
  return got;
}

const line = (v) => {
  const [a, b] = v.split(".");
  return a === "0" ? `0.${b}` : a;
};

const young = [];
const behind = [];
const unknown = [];
for (const [name, versionsSet] of locked()) {
  let versions;
  try {
    versions = await versionsOf(name, versionsSet);
  } catch (e) {
    unknown.push(`${name}: ${e.message}`);
    continue;
  }
  const eligible = versions
    .filter((v) => !v.yanked && Date.parse(v.at) <= cutoff && !v.num.split("+")[0].includes("-"))
    .sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
  for (const version of versionsSet) {
    const v = versions.find((x) => x.num === version);
    if (!v) {
      unknown.push(`${name}@${version}: not on crates.io`);
    } else if (Date.parse(v.at) > cutoff) {
      const older = eligible.find((x) => line(x.num) === line(version) && Date.parse(x.at) < Date.parse(v.at));
      young.push(
        `${name}@${version} published ${v.at.slice(0, 10)}; newest old enough: ${older ? older.num : "none on this line"}`,
      );
    }
  }
  if (report) {
    for (const version of versionsSet) {
      const newest = eligible.find((v) => line(v.num) === line(version));
      const have = versions.find((x) => x.num === version);
      if (newest && have && Date.parse(newest.at) > Date.parse(have.at)) {
        behind.push(`${name} ${version} -> ${newest.num} (${newest.at.slice(0, 10)})`);
      }
    }
  }
}

if (report && behind.length) console.log(`Newer versions at least ${days} days old:\n  ${behind.join("\n  ")}`);
if (unknown.length) console.error(`Could not check:\n  ${unknown.join("\n  ")}`);
if (young.length) {
  console.error(`Locked crates published less than ${days} days ago:\n  ${young.join("\n  ")}`);
  console.error("Move each down: cargo update -p <name>@<version> --precise <older version>");
}
if (young.length || unknown.length) process.exit(1);
console.log(`deps-age: every locked crate is at least ${days} days old.`);
