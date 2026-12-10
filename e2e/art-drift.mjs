import { readFileSync } from "node:fs";
import { buildTreeModel } from "../app/ui/tree-model.js";

const TREE_BASE = "https://raw.githubusercontent.com/grindinggear/poe2-skilltree-export/main";
const TRADE_BASE = "https://www.pathofexile.com";
const CDN_BASE = "https://web.poecdn.com";
const USER_AGENT = "WayOfExile/art-drift (+https://wayofexile.com)";
const IMAGE_CAP = 4 * 1024 * 1024;
const BUNDLED = new URL("../app/ui/art/tree/", import.meta.url);
const ICON_PREFIX = { normal: "normalActive", notable: "notableActive", keystone: "keystoneActive" };
const REBUILD = "rebuild app/ui/art/tree (data.json, atlas.json, sheets) from the current game client";

function bundledJson(name) {
  return JSON.parse(readFileSync(new URL(name, BUNDLED), "utf8"));
}

function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === "object") return Object.fromEntries(Object.keys(value).sort().map((key) => [key, canonical(value[key])]));
  return value;
}

function artKeys(data) {
  const keys = new Set();
  for (const node of Object.values(data.nodes ?? {})) {
    if (node.activeEffectImage) keys.add(`masteryEffectActive:${node.activeEffectImage}`);
  }
  for (const entry of data.classes ?? []) {
    if (!entry.ascendancies?.length) continue;
    keys.add(`class${entry.name}:Class0`);
    entry.ascendancies.forEach((asc, slot) => {
      if (asc?.image) keys.add(`class${entry.name}:Class${slot + 1}`);
    });
  }
  return keys;
}

const results = [];

function expectTrue(what, condition) {
  if (!condition) throw new Error(what);
}

function isPng(bytes) {
  return bytes.length >= 8
    && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47
    && bytes[4] === 0x0d && bytes[5] === 0x0a && bytes[6] === 0x1a && bytes[7] === 0x0a;
}

function isWebp(bytes) {
  return bytes.length >= 12
    && bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46
    && bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50;
}

function validTriples(header) {
  if (!header) return false;
  const parts = header.split(",").map((part) => part.trim()).filter(Boolean);
  return parts.length > 0 && parts.every((part) => /^\d+:\d+:\d+$/.test(part));
}

async function fetchOk(url, init = {}) {
  const response = await fetch(url, {
    redirect: "manual",
    signal: AbortSignal.timeout(45_000),
    ...init,
    headers: { "user-agent": USER_AGENT, ...(init.headers ?? {}) },
  });
  expectTrue(`${url} returned HTTP ${response.status}`, response.status === 200);
  return response;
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
  let treeData = null;

  await check("bundled tree: every drawn node, connector, and ascendancy resolves extracted art and geometry", async () => {
    const treeData = bundledJson("data.json");
    const atlas = bundledJson("atlas.json");
    for (const [name, sheet] of Object.entries(atlas.sheets)) {
      const bytes = readFileSync(new URL(sheet.file, BUNDLED));
      expectTrue(`${sheet.file} is a WebP`, isWebp(bytes));
      expectTrue(`${name} is at most 4096 px`, sheet.w <= 4096 && sheet.h <= 4096);
    }
    const outside = Object.entries(atlas.frames).filter(([, frame]) => {
      const sheet = atlas.sheets[frame.sheet];
      return !sheet || frame.x < 0 || frame.y < 0 || frame.x + frame.w > sheet.w || frame.y + frame.h > sheet.h || !(frame.worldW > 0 && frame.worldH > 0);
    });
    expectTrue(`frames outside their sheet or without world size: ${outside.slice(0, 5).map(([key]) => key).join(", ")}`, outside.length === 0);
    const model = buildTreeModel(treeData, atlas);
    const drawn = model.nodes.filter((node) => !node.hidden && node.kind !== "classStart");
    const noFrame = drawn.filter((node) => !node.frames || node.frames.some((frame) => !frame));
    expectTrue(`drawn nodes without all three frames: ${noFrame.slice(0, 5).map((node) => `${node.skill} ${node.name}`).join(", ")}`, noFrame.length === 0);
    const noIcon = drawn.filter((node) => ICON_PREFIX[node.kind] && !node.icon);
    expectTrue(`drawn nodes without an icon: ${noIcon.slice(0, 5).map((node) => `${node.skill} ${node.name}`).join(", ")}`, noIcon.length === 0);
    const noEffect = model.nodes.filter((node) => node.kind === "mastery" && !node.effect && treeData.nodes[String(node.skill)]?.activeEffectImage);
    expectTrue(`mastery effects without art: ${noEffect.length}`, noEffect.length === 0);
    expectTrue(`expected >= 4000 drawn connectors, saw ${model.edges.length}`, model.edges.length >= 4000);
    const arcs = model.edges.filter((edge) => edge.arc);
    expectTrue(`expected >= 1000 orbit arcs, saw ${arcs.length}`, arcs.length >= 1000);
    const skewed = arcs.filter((edge) => {
      const a = model.nodes[edge.a];
      const b = model.nodes[edge.b];
      return Math.abs(Math.hypot(a.x - edge.arc.cx, a.y - edge.arc.cy) - Math.hypot(b.x - edge.arc.cx, b.y - edge.arc.cy)) > 1;
    });
    expectTrue(`arcs whose ends sit on different radii: ${skewed.length}`, skewed.length === 0);
    expectTrue("connector texture array with three states", model.line?.states?.length === 3 && atlas.sheets[model.line.sheet]?.layers === 3);
    expectTrue("centre circle art present", model.centerCircle.every(Boolean));
    expectTrue("background tile present", Boolean(model.backgroundTile));
    expectTrue("disabled colour matrices present", ["skills", "mastery"].every((kind) => model.disabled?.[kind]?.matrix?.length === 3));
    expectTrue(`expected >= 20 placed ascendancies, saw ${model.ascendancyArt.length}`, model.ascendancyArt.length >= 20);
    const withImage = treeData.classes.flatMap((entry) => (entry.ascendancies ?? []).map((asc, slot) => asc?.image && { id: asc.id, key: `class${entry.name}:Class${slot + 1}` }).filter(Boolean));
    const misplaced = withImage.filter((asc) => model.ascendancyArt.find((art) => art.ascendancy === asc.id)?.frame.key !== asc.key);
    expectTrue(`ascendancies not placed with the art of their raw array slot: ${misplaced.map((asc) => asc.id).join(", ")}`, misplaced.length === 0);
    expectTrue("every class with ascendancies has a start node", treeData.classes.every((entry, index) => !entry.ascendancies?.length || model.startByClass.has(index)));
    const missingVariant = treeData.classes.flatMap((entry) => entry.ascendancies ?? []).filter((asc) => asc?.overridePairs && !Array.isArray(asc.overridePairs) && Object.keys(asc.overridePairs).length && model.variants.get(asc.id)?.swaps.size !== Object.keys(asc.overridePairs).length);
    expectTrue(`alternate ascendancies whose override nodes do not all resolve: ${missingVariant.map((asc) => asc.id).join(", ")}`, missingVariant.length === 0);
  });

  await check("ggg tree: the live official export matches the bundled tree data and art", async () => {
    const live = await (await fetchOk(`${TREE_BASE}/data.json`)).json();
    const bundled = bundledJson("data.json");
    const atlas = bundledJson("atlas.json");
    const model = buildTreeModel(live, atlas);
    const noIcon = model.nodes.filter((node) => !node.hidden && ICON_PREFIX[node.kind] && !node.icon);
    expectTrue(`live passives whose icons are not in the bundled atlas (${REBUILD}): ${noIcon.slice(0, 5).map((node) => `${node.skill} ${node.name}`).join(", ")}`, noIcon.length === 0);
    const missingArt = [...artKeys(live)].filter((key) => !atlas.frames[key]);
    expectTrue(`live art keys missing from the bundled atlas (${REBUILD}): ${missingArt.slice(0, 5).join(", ")}`, missingArt.length === 0);
    const changed = Object.keys({ ...live.nodes, ...bundled.nodes }).filter((key) => JSON.stringify(canonical(live.nodes[key])) !== JSON.stringify(canonical(bundled.nodes[key])));
    expectTrue(`live nodes differ from the bundled data.json (${REBUILD}): ${changed.length} changed, e.g. ${changed.slice(0, 5).join(", ")}`, changed.length === 0);
    expectTrue(`live tree data differs from the bundled data.json outside nodes (${REBUILD})`, JSON.stringify(canonical({ ...live, nodes: null })) === JSON.stringify(canonical({ ...bundled, nodes: null })));
  });

  await check("ggg trade2: static catalog returns signed /gen/image/ paths", async () => {
    const response = await fetchOk(`${TRADE_BASE}/api/trade2/data/static`);
    const data = await response.json();
    expectTrue("result is an array", Array.isArray(data.result));
    const entries = data.result.flatMap((group) => group.entries ?? []).filter((entry) => entry.text && entry.image);
    expectTrue(`expected >= 100 static entries, saw ${entries.length}`, entries.length >= 100);
    const signed = entries.filter((entry) => entry.image.startsWith("/gen/image/"));
    expectTrue(`expected signed /gen/image/ paths (${signed.length}/${entries.length})`, signed.length >= entries.length * 0.9);
  });

  await check("ggg trade2: items catalog groups gems, weapons, and uniques", async () => {
    const response = await fetchOk(`${TRADE_BASE}/api/trade2/data/items`);
    const data = await response.json();
    expectTrue("result is an array", Array.isArray(data.result));
    const gemGroup = data.result.find((group) => group.id === "gem");
    expectTrue("gem group present", Boolean(gemGroup && Array.isArray(gemGroup.entries)));
    expectTrue("Ice Nova present in gem group", gemGroup.entries.some((entry) => entry.type === "Ice Nova"));
    expectTrue("tiered support gem (suffix I) present", gemGroup.entries.some((entry) => typeof entry.type === "string" && entry.type.endsWith(" I")));
    const weaponGroup = data.result.find((group) => group.id === "weapon");
    expectTrue("weapon group present", Boolean(weaponGroup && Array.isArray(weaponGroup.entries)));
    expectTrue("Rattling Sceptre non-unique entry present", weaponGroup.entries.some((entry) => entry.type === "Rattling Sceptre" && !entry.flags?.unique));
    expectTrue("unique weapon entries carry flags.unique", weaponGroup.entries.some((entry) => entry.flags?.unique && entry.name && entry.type));
  });

  await check("ggg trade2: nonunique search, fetch, rate-limit headers, and web.poecdn.com image", async () => {
    const body = {
      query: {
        status: { option: "any" },
        type: "Rattling Sceptre",
        filters: { type_filters: { filters: { rarity: { option: "nonunique" } } } },
      },
      sort: { price: "asc" },
    };
    const searchResp = await fetchOk(`${TRADE_BASE}/api/trade2/search/poe2/Standard`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    expectTrue("x-rate-limit-ip parses as triples", validTriples(searchResp.headers.get("x-rate-limit-ip")));
    expectTrue("x-rate-limit-ip-state parses as triples", validTriples(searchResp.headers.get("x-rate-limit-ip-state")));
    const searched = await searchResp.json();
    expectTrue("search returned id and listing", typeof searched.id === "string" && searched.id.length > 0 && Array.isArray(searched.result) && searched.result.length > 0);
    const first = searched.result[0];
    expectTrue("listing id is alphanumeric", /^[a-zA-Z0-9]+$/.test(first));

    const fetchUrl = `${TRADE_BASE}/api/trade2/fetch/${first}?query=${encodeURIComponent(searched.id)}&realm=poe2`;
    const fetchResp = await fetchOk(fetchUrl);
    const fetched = await fetchResp.json();
    const item = fetched.result?.[0]?.item;
    expectTrue("fetched item has icon URL on web.poecdn.com", typeof item?.icon === "string" && item.icon.startsWith(`${CDN_BASE}/gen/image/`));
    expectTrue(`nonunique search returned rarity ${item?.rarity}`, item?.rarity !== "Unique");

    const imgResp = await fetchOk(item.icon);
    const img = new Uint8Array(await imgResp.arrayBuffer());
    expectTrue(`icon is valid PNG/WebP under 4 MB (${img.length} bytes)`, (isPng(img) || isWebp(img)) && img.length <= IMAGE_CAP);
  });

  const passed = results.filter((entry) => entry.ok).length;
  process.stdout.write(`\n${passed}/${results.length} passed\n`);
  process.exit(passed === results.length ? 0 : 1);
}

main();
