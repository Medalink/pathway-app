import { spawnSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";
import { CHARACTER, CLASS, appendedLog, areaLines, buildPlannerJson, cleanEnv, logWriter, writeFixture } from "../../e2e/fixture.mjs";

const REPO = path.resolve(import.meta.dirname, "../..");
const UI = path.join(REPO, "app", "ui");
const LAB = import.meta.dirname;
const USAGE = "usage: node tools/overlay-lab/serve.mjs [--port 5178] [--cli <wayofexile.exe>] [--backdrop <game screenshot>]";

const { values: opts } = parseArgs({
  options: {
    port: { type: "string", default: "5178" },
    backdrop: { type: "string" },
    cli: { type: "string", default: path.join(REPO, "target", "debug", process.platform === "win32" ? "wayofexile.exe" : "wayofexile") },
  },
});
if (!fs.existsSync(opts.cli)) {
  console.error(`${opts.cli} is missing: run \`cargo build -p wayofexile --locked\` or pass --cli\n${USAGE}`);
  process.exit(2);
}

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css", ".json": "application/json", ".webp": "image/webp", ".png": "image/png", ".svg": "image/svg+xml", ".woff2": "font/woff2", ".ttf": "font/ttf" };

function cli(...args) {
  const run = spawnSync(opts.cli, args, { encoding: "utf8", env: cleanEnv(), timeout: 60_000, windowsHide: true, maxBuffer: 64 * 1024 * 1024 });
  if (run.status !== 0) throw new Error(`wayofexile ${args[0]} failed: ${run.stderr}`);
  return JSON.parse(run.stdout);
}

function gameDataView() {
  const raw = JSON.parse(fs.readFileSync(path.join(REPO, "crates", "wayofexile-core", "data", "poe2_data.json"), "utf8"));
  const withArtKey = ({ art_key: artKey, ...rest }) => ({ ...rest, artKey: rest.artKey ?? artKey ?? null });
  return {
    patch: raw.patch,
    xp: raw.xp,
    towns: raw.towns,
    hideout: raw.hideout,
    atlasFrom: raw.atlas_from,
    atlas: raw.atlas,
    parts: raw.parts.map(withArtKey),
    stops: raw.stops.map(withArtKey),
  };
}

function swapBuild() {
  const build = JSON.parse(buildPlannerJson().replace(/^﻿/, ""));
  build.skills[1].level_interval = [4, 12];
  build.skills[2].level_interval = [13, 40];
  build.inventory_slots[0].level_interval = [1, 12];
  build.inventory_slots.push({ inventory_id: "Weapon1", level_interval: [13, 40], additional_text: "Lupine Sceptre\n1. 20% increased Spell Damage" });
  return JSON.stringify(build);
}

function scenes(root) {
  const fx = writeFixture(root);
  fs.writeFileSync(path.join(fx.docs, "BuildPlanner", "Demo.build"), swapBuild());
  cli("scan", "--game", fx.game, "--docs", fx.docs, "--pob", fx.pob, "--out", fx.out);
  const status = () => cli("status", "--out", fx.out);
  const append = (write) => {
    const log = logWriter();
    write(log, Date.now());
    fs.appendFileSync(fx.clientTxt, log.text());
    return status();
  };
  fs.appendFileSync(fx.clientTxt, appendedLog(Date.now() - 20_000, { notice: false }));
  const farmlands = append((log, at) => {
    log.at(at, "Successfully allocated passive skill id: armour7, name: Armour");
    log.at(at + 1000, "Successfully allocated passive skill id: stun_threshold13, name: Stun Threshold");
  });
  const levelUp = append((log, at) => log.at(at, `: ${CHARACTER} (${CLASS}) is now level 13`));
  const manor = append((log, at) => areaLines(log, at, "G1_15", 15));
  const town = append((log, at) => areaLines(log, at, "G2_town", 16));
  return { farmlands, levelUp, manor, town };
}

const root = fs.mkdtempSync(path.join(os.tmpdir(), "wayofexile-overlay-lab-"));
const cleanup = () => fs.rmSync(root, { recursive: true, force: true });
let data;
try {
  data = { game: gameDataView(), scenes: scenes(root), backdrop: Boolean(opts.backdrop) };
} finally {
  cleanup();
}

const clients = new Set();
let pending = null;
const notify = (kind) => {
  clearTimeout(pending);
  pending = setTimeout(() => {
    for (const res of clients) res.write(`data: ${kind}\n\n`);
  }, 80);
};
fs.watch(UI, { recursive: true }, () => notify("ui"));
fs.watch(LAB, { recursive: true }, () => notify("lab"));

const BRIDGE_TAG = `<script src="/lab/bridge.js"></script>\n  <script type="module"`;

function sendFile(res, file) {
  const type = TYPES[path.extname(file)] ?? "application/octet-stream";
  if (path.basename(file) === "overlay.html") {
    const html = fs.readFileSync(file, "utf8").replace(`<script type="module"`, BRIDGE_TAG);
    res.writeHead(200, { "content-type": type, "cache-control": "no-store" });
    return res.end(html);
  }
  res.writeHead(200, { "content-type": type, "cache-control": "no-store" });
  fs.createReadStream(file).pipe(res);
}

function resolveUnder(base, rel) {
  const file = path.resolve(base, `.${rel}`);
  return file.startsWith(base + path.sep) && fs.existsSync(file) && fs.statSync(file).isFile() ? file : null;
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url ?? "/", "http://lab");
  const route = decodeURIComponent(url.pathname);
  if (route === "/lab/events") {
    res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
    res.write("retry: 1000\n\n");
    clients.add(res);
    req.on("close", () => clients.delete(res));
    return;
  }
  if (route === "/lab/data.json") {
    res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
    return res.end(JSON.stringify(data));
  }
  if (route === "/lab/backdrop" && opts.backdrop) return sendFile(res, opts.backdrop);
  if (route === "/") return sendFile(res, path.join(LAB, "lab.html"));
  const file = route.startsWith("/lab/") ? resolveUnder(LAB, route.slice(4)) : resolveUnder(UI, route);
  if (!file) {
    res.writeHead(404);
    return res.end();
  }
  sendFile(res, file);
});

server.listen(Number(opts.port), "127.0.0.1", () => {
  console.log(`overlay lab: http://127.0.0.1:${server.address().port}/`);
});
