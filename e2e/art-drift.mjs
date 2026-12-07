const TREE_BASE = "https://raw.githubusercontent.com/grindinggear/poe2-skilltree-export/main";
const TRADE_BASE = "https://www.pathofexile.com";
const CDN_BASE = "https://web.poecdn.com";
const USER_AGENT = "Pathway/art-drift (+https://github.com/Medalink/pathway-app)";
const IMAGE_CAP = 4 * 1024 * 1024;
const NODE_PREFIXES = ["notableActive", "keystoneActive", "normalActive"];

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

function validRect(rect) {
  return rect && typeof rect.x === "number" && typeof rect.y === "number" && rect.w > 0 && rect.h > 0;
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

  await check("ggg tree: data.json matches RawTree schema for every node and class", async () => {
    const response = await fetchOk(`${TREE_BASE}/data.json`);
    treeData = await response.json();
    expectTrue("nodes is a plain object", treeData.nodes && typeof treeData.nodes === "object" && !Array.isArray(treeData.nodes));
    const allNodes = Object.entries(treeData.nodes);
    for (const [key, node] of allNodes) {
      expectTrue(`node ${key} is an object`, Boolean(node && typeof node === "object" && !Array.isArray(node)));
      expectTrue(`node ${key}.skill is u32 or null`, node.skill == null || (Number.isInteger(node.skill) && node.skill >= 0 && node.skill <= 0xffffffff));
      expectTrue(`node ${key}.name is string or null`, node.name == null || typeof node.name === "string");
      expectTrue(`node ${key}.icon is string or null`, node.icon == null || typeof node.icon === "string");
      expectTrue(`node ${key}.isNotable is bool or omitted`, node.isNotable === undefined || typeof node.isNotable === "boolean");
      expectTrue(`node ${key}.isKeystone is bool or omitted`, node.isKeystone === undefined || typeof node.isKeystone === "boolean");
    }
    const nodes = allNodes.map(([, node]) => node).filter((node) => typeof node.skill === "number" && typeof node.icon === "string");
    expectTrue(`expected >= 1000 passive nodes with skill+icon, saw ${nodes.length}`, nodes.length >= 1000);
    expectTrue("classes is an array", Array.isArray(treeData.classes));
    expectTrue(`expected >= 8 classes, saw ${treeData.classes.length}`, treeData.classes.length >= 8);
    for (const [index, entry] of treeData.classes.entries()) {
      expectTrue(`classes[${index}] has string name`, Boolean(entry && typeof entry === "object" && typeof entry.name === "string"));
      if (entry.ascendancies !== undefined) {
        expectTrue(`classes[${index}].ascendancies is an array`, Array.isArray(entry.ascendancies));
        for (const [slot, asc] of entry.ascendancies.entries()) {
          expectTrue(`classes[${index}].ascendancies[${slot}] is null or object with optional string name`, asc === null || (typeof asc === "object" && (asc.name == null || typeof asc.name === "string")));
        }
      }
    }
    const warrior = treeData.classes.find((entry) => entry.name === "Warrior");
    expectTrue("Warrior class present", Boolean(warrior && Array.isArray(warrior.ascendancies)));
    expectTrue("Warrior slot 0 is Titan", warrior.ascendancies[0]?.name === "Titan");
    const ranger = treeData.classes.find((entry) => entry.name === "Ranger");
    expectTrue("Ranger class present", Boolean(ranger && Array.isArray(ranger.ascendancies)));
    const rangerNames = ranger.ascendancies.filter(Boolean).map((entry) => entry.name);
    expectTrue("Ranger includes Deadeye and Pathfinder", rangerNames.includes("Deadeye") && rangerNames.includes("Pathfinder"));
  });

  await check("ggg tree: skills.json frames match data.json icons and skills.webp is valid WebP", async () => {
    expectTrue("treeData loaded", Boolean(treeData));
    const jsonResp = await fetchOk(`${TREE_BASE}/assets/skills.json`);
    const skills = await jsonResp.json();
    expectTrue("skills.json has frames object", skills.frames && typeof skills.frames === "object");
    const notables = Object.values(treeData.nodes).filter((node) => node.isNotable && typeof node.icon === "string");
    expectTrue("notables found in data.json", notables.length > 50);
    const matched = notables.filter((node) => NODE_PREFIXES.some((prefix) => validRect(skills.frames[`${prefix}:${node.icon}`]?.frame)));
    expectTrue(`expected most notables to match skills.json frames (${matched.length}/${notables.length})`, matched.length >= notables.length * 0.8);
    const webpResp = await fetchOk(`${TREE_BASE}/assets/skills.webp`);
    const webp = new Uint8Array(await webpResp.arrayBuffer());
    expectTrue(`skills.webp is valid WebP under 4 MB (${webp.length} bytes)`, isWebp(webp) && webp.length <= IMAGE_CAP);
  });

  await check("ggg tree: ascendancy class sheets align with array slot positions", async () => {
    expectTrue("treeData loaded", Boolean(treeData));
    for (const className of ["Warrior", "Ranger"]) {
      const entry = treeData.classes.find((item) => item?.name === className);
      expectTrue(`${className} found`, Boolean(entry));
      const stem = `background-${className.toLowerCase()}`;
      const jsonResp = await fetchOk(`${TREE_BASE}/assets/${stem}.json`);
      const sheet = await jsonResp.json();
      entry.ascendancies.forEach((asc, index) => {
        if (!asc?.name) return;
        const key = `class${className}:Class${index + 1}`;
        expectTrue(`${stem}.json missing frame ${key} for ${asc.name}`, validRect(sheet.frames?.[key]?.frame));
      });
      const webpResp = await fetchOk(`${TREE_BASE}/assets/${stem}.webp`);
      const webp = new Uint8Array(await webpResp.arrayBuffer());
      expectTrue(`${stem}.webp is valid WebP under 4 MB (${webp.length} bytes)`, isWebp(webp) && webp.length <= IMAGE_CAP);
    }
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
