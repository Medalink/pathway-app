import { PRESETS, applyPreset } from "/shared.js";

const data = await (await fetch("/lab/data.json")).json();
const frame = document.getElementById("overlay");
const stage = document.getElementById("stage");
const status = document.getElementById("status");

const GRADES = {
  Upgrade: { name: "Dread Song", base: "Rattling Sceptre", itemClass: "Sceptres", rarity: "Rare", itemLevel: 12, slot: "Weapon1", scorePct: 92, verdict: "Upgrade", matchedMods: [{ target: "10% increased Spell Damage", actual: "16% increased Spell Damage", matched: true }, { target: "+20 to maximum Mana", actual: "+25 to maximum Mana", matched: true }] },
  Sidegrade: { name: "Gloom Shell", base: "Riveted Mitts", itemClass: "Gloves", rarity: "Magic", itemLevel: 11, slot: "Gloves", scorePct: 58, verdict: "Sidegrade", matchedMods: [{ target: "+12 to Armour", actual: "+9 to Armour", matched: true }, { target: "+10% to Cold Resistance", actual: "", matched: false }] },
  "Low match": { name: "Rusted Cuirass", base: "Rusted Cuirass", itemClass: "Body Armours", rarity: "Normal", itemLevel: 8, slot: "BodyArmour", scorePct: 12, verdict: "Low match", matchedMods: [{ target: "+30 to maximum Life", actual: "", matched: false }, { target: "+15% to Fire Resistance", actual: "", matched: false }] },
};

let cfg = { ...data.scenes.farmlands.overlay, visible: true };
let scene = "farmlands";
let listeners = new Map();

function snapshot(key = scene) {
  const base = data.scenes[key];
  return { ...base, overlay: cfg, run: { ...base.run, gameFocused: true } };
}

function emit(event, payload) {
  for (const handler of listeners.get(event) ?? []) handler({ event, payload });
}

function setConfig(next) {
  cfg = next;
  emit("wayofexile:overlay", cfg);
  syncControls();
  return cfg;
}

const COMMANDS = {
  get_game_data: () => data.game,
  app_state: () => snapshot(),
  set_overlay_config: ({ config }) => setConfig(config),
  set_overlay_edit_mode: ({ editMode }) => setConfig({ ...cfg, editMode }),
  set_overlay_visible: ({ visible }) => setConfig({ ...cfg, visible }),
  read_local_art: () => null,
};

window.overlayLab = {
  HOLD_FROM_MS: 15_000,
  holdCards: true,
  async invoke(cmd, args) {
    const run = COMMANDS[cmd];
    if (!run) throw new Error(`overlay lab has no ${cmd}`);
    return structuredClone(run(args));
  },
  listen(win, event, handler) {
    if (win !== frame.contentWindow) return () => {};
    const list = listeners.get(event) ?? [];
    list.push(handler);
    listeners.set(event, list);
    return () => list.splice(list.indexOf(handler), 1);
  },
};

function backdrop() {
  const run = data.scenes[scene].run;
  const stop = data.game.stops.find((entry) => entry.id === run.areaId);
  const part = data.game.parts.find((entry) => entry.from <= (run.level ?? 1) && (run.level ?? 1) <= entry.to);
  const key = stop?.artKey ?? part?.artKey;
  stage.style.backgroundImage = key ? `url("/art/zones/${key}")` : "none";
}

function describe() {
  const run = data.scenes[scene].run;
  status.textContent = `${run.areaName} · level ${run.level}${cfg.widgets?.item?.enabled ? " · item grades show in the Item widget while it is on" : ""}`;
}

function loadOverlay(key) {
  scene = key;
  listeners = new Map();
  frame.src = `/overlay.html?t=${Date.now()}`;
  backdrop();
  describe();
}

function moveTo(key) {
  scene = key;
  emit("wayofexile:state", snapshot());
  backdrop();
  describe();
}

function fit() {
  const [w, h] = document.getElementById("resolution").value.split("x").map(Number);
  const room = stage.parentElement.getBoundingClientRect();
  const scale = Math.min((room.width - 24) / w, (room.height - 24) / h);
  stage.style.width = `${w}px`;
  stage.style.height = `${h}px`;
  stage.style.transform = `translate(-50%, -50%) scale(${scale})`;
}

const presetSelect = document.getElementById("preset");
presetSelect.append(new Option("Preset…", ""), ...Object.entries(PRESETS).map(([key, preset]) => new Option(preset.label, key)));
const opacity = document.getElementById("opacity");
const fontScale = document.getElementById("font-scale");
const edit = document.getElementById("edit");
const hold = document.getElementById("hold");
const dim = document.getElementById("dim");

function syncControls() {
  opacity.value = cfg.opacity ?? 40;
  fontScale.value = cfg.fontScale ?? 100;
  for (const input of [opacity, fontScale, dim]) input.nextElementSibling.value = input.value;
  edit.setAttribute("aria-pressed", String(Boolean(cfg.editMode)));
  describe();
}

for (const button of document.querySelectorAll("[data-scene]")) {
  button.addEventListener("click", () => moveTo(button.dataset.scene));
}
document.getElementById("replay").addEventListener("click", () => loadOverlay("farmlands"));
for (const button of document.querySelectorAll("[data-grade]")) {
  button.addEventListener("click", () => emit("wayofexile:item-graded", GRADES[button.dataset.grade]));
}
document.getElementById("hotkey").addEventListener("click", () => emit("wayofexile:hotkey-toast", "Vendor regex copied"));
presetSelect.addEventListener("change", () => {
  if (presetSelect.value) setConfig(applyPreset(cfg, presetSelect.value));
  presetSelect.value = "";
});
opacity.addEventListener("input", () => setConfig({ ...cfg, opacity: Number(opacity.value) }));
fontScale.addEventListener("input", () => setConfig({ ...cfg, fontScale: Number(fontScale.value) }));
edit.addEventListener("click", () => setConfig({ ...cfg, editMode: !cfg.editMode }));
hold.addEventListener("click", () => {
  window.overlayLab.holdCards = !window.overlayLab.holdCards;
  hold.setAttribute("aria-pressed", String(window.overlayLab.holdCards));
});
dim.addEventListener("input", () => {
  stage.style.setProperty("--dim", dim.value / 100);
  dim.nextElementSibling.value = dim.value;
});
document.getElementById("resolution").addEventListener("change", fit);
window.addEventListener("resize", fit);

new EventSource("/lab/events").addEventListener("message", (event) => {
  if (event.data === "lab") location.reload();
  else loadOverlay(scene);
});

syncControls();
fit();
loadOverlay("farmlands");
