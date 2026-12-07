import fs from "node:fs";
import path from "node:path";

const REPO = path.resolve(import.meta.dirname, "..");
const GUIDE_URL = "https://maxroll.gg/poe2/build-guides/disciple-of-varashta-minion-build-guide";
const PLANNER_URL = "https://planners.maxroll.gg/profiles/poe2/lo2p80kj";
const POBBIN_MISSING_RAW = "https://pobb.in/wayofexile-drift-missing-000/raw";
const USER_AGENT = "WayOfExile/build-import-drift (+https://wayofexile.com)";

const results = [];

function expectTrue(what, condition) {
  if (!condition) throw new Error(what);
}

async function fetchStatus(url, expectedStatus) {
  const response = await fetch(url, {
    redirect: "manual",
    signal: AbortSignal.timeout(30_000),
    headers: { "user-agent": USER_AGENT },
  });
  expectTrue(`${url} returned HTTP ${response.status}, expected ${expectedStatus}`, response.status === expectedStatus);
  return response;
}

function findPlanner(node) {
  if (!node || typeof node !== "object") return null;
  if (Array.isArray(node)) {
    for (const item of node) {
      const hit = findPlanner(item);
      if (hit) return hit;
    }
    return null;
  }
  if (node.type === "planner" && node.data != null) return node;
  for (const val of Object.values(node)) {
    const hit = findPlanner(val);
    if (hit) return hit;
  }
  return null;
}

function extractRemixJson(html) {
  const marker = "window.__remixContext";
  const idx = html.indexOf(marker);
  expectTrue("window.__remixContext marker present", idx >= 0);
  const eq = html.indexOf("=", idx + marker.length);
  expectTrue("assignment after __remixContext", eq >= 0);
  const start = html.indexOf("{", eq + 1);
  expectTrue("opening brace after __remixContext =", start >= 0);
  let depth = 0;
  let inString = false;
  let escaped = false;
  for (let i = start; i < html.length; i++) {
    const ch = html[i];
    if (inString) {
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === '"') inString = false;
    } else if (ch === '"') {
      inString = true;
    } else if (ch === "{") {
      depth++;
    } else if (ch === "}") {
      depth--;
      if (depth === 0) return JSON.parse(html.slice(start, i + 1));
    }
  }
  throw new Error("unterminated __remixContext JSON object");
}

function validatePlannerData(data, game) {
  expectTrue("profiles is a non-empty array", Array.isArray(data.profiles) && data.profiles.length >= 1);
  expectTrue("items is an object", Boolean(data.items && typeof data.items === "object" && !Array.isArray(data.items)));
  const first = data.profiles[0];
  expectTrue("first profile has name and ascendancy", typeof first.name === "string" && typeof first.ascendancy === "string");
  expectTrue(`ascendancy ${first.ascendancy} resolves in GameData`, Boolean(game.ascendancies[first.ascendancy]));
  const steps = first.skills?.steps;
  expectTrue("skills.steps is a non-empty array", Array.isArray(steps) && steps.length >= 1);
  const gemIds = new Set();
  for (const step of steps) {
    for (const group of step.skills ?? []) {
      for (const gem of group.gems ?? []) {
        if (typeof gem?.id === "string" && gem.id) gemIds.add(gem.id);
      }
    }
  }
  expectTrue(`expected >= 5 gem IDs, saw ${gemIds.size}`, gemIds.size >= 5);
  const normGems = new Set(Object.keys(game.gems).map((id) => id.toLowerCase().replace("/gems/", "/gem/")));
  const matchedGems = [...gemIds].filter((id) => game.gems[id] || normGems.has(id.toLowerCase().replace("/gems/", "/gem/")));
  expectTrue(`expected >= 80% gems matched (${matchedGems.length}/${gemIds.size})`, matchedGems.length >= gemIds.size * 0.8);

  const history = first.passives?.variants?.[0]?.history;
  expectTrue("passives.variants[0].history is a non-empty array", Array.isArray(history) && history.length >= 10);
  const graphIds = new Set(Object.values(game.passives).map((p) => p.graph_id));
  const matchedPassives = history.filter((id) => graphIds.has(id));
  expectTrue(`expected >= 80% passives matched (${matchedPassives.length}/${history.length})`, matchedPassives.length >= history.length * 0.8);

  const slotItems = first.equipment?.variants?.[0]?.items;
  expectTrue("equipment.variants[0].items is an object", Boolean(slotItems && typeof slotItems === "object"));
  const refs = Object.values(slotItems).map(String);
  expectTrue("at least one equipped item resolves in data.items", refs.some((id) => Boolean(data.items[id])));
}

async function check(name, run) {
  try {
    await run();
    results.push({ name, ok: true });
    process.stdout.write(`ok   ${name}\n`);
  } catch (error) {
    results.push({ name, ok: false });
    process.stdout.write(`FAIL ${name}\n    ${String(error.message ?? error).replace(/\n/g, "\n    ")}\n`);
  }
}

async function main() {
  const game = JSON.parse(fs.readFileSync(path.join(REPO, "crates/wayofexile-core/data/poe2_data.json"), "utf8"));

  await check("maxroll guide: HTML embeds __remixContext planner matching GameData", async () => {
    const resp = await fetchStatus(GUIDE_URL, 200);
    const html = await resp.text();
    const ctx = extractRemixJson(html);
    const post = ctx.state?.loaderData?.["branch-posts"]?.post;
    expectTrue("branch-posts.post.gutenbergBlock exists", Boolean(post?.gutenbergBlock));
    const planner = findPlanner(post.gutenbergBlock);
    expectTrue("embedded planner block found", Boolean(planner));
    const data = typeof planner.data === "string" ? JSON.parse(planner.data) : planner.data;
    validatePlannerData(data, game);
  });

  await check("maxroll planner API: profiles/poe2/<id> returns valid planner JSON", async () => {
    const resp = await fetchStatus(PLANNER_URL, 200);
    const payload = await resp.json();
    expectTrue("planner id present", typeof payload.id === "string" && payload.id.length > 0);
    expectTrue("planner name present", typeof payload.name === "string" && payload.name.length > 0);
    const data = typeof payload.data === "string" ? JSON.parse(payload.data) : payload.data;
    validatePlannerData(data, game);
  });

  await check("pobb.in: /<id>/raw endpoint responds cleanly without anti-bot block", async () => {
    await fetchStatus(POBBIN_MISSING_RAW, 404);
  });

  const passed = results.filter((entry) => entry.ok).length;
  process.stdout.write(`\n${passed}/${results.length} passed\n`);
  process.exit(passed === results.length ? 0 : 1);
}

main();
