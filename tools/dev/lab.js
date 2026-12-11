import { PRESETS, WIDGETS, applyPreset, ignoresClicks, withWidget } from "/shared.js";

const frame = document.getElementById("overlay");
const stage = document.getElementById("stage");
const status = document.getElementById("status");

async function ipc(cmd, args = {}) {
  const answer = await fetch("/ipc", { method: "POST", body: JSON.stringify({ cmd, args }) });
  const body = await answer.json();
  if (!body.ok) throw new Error(body.error);
  return body.value;
}

const post = (route, body) => fetch(route, { method: "POST", body: JSON.stringify(body) });
const info = await (await fetch("/__dev/info")).json();
const game = await ipc("get_game_data");
let snap = await ipc("app_state");
let cfg = snap.overlay;

window.overlayLab = { HOLD_FROM_MS: 10_000, holdCards: true };

let sending = null;
let queued = null;
function setConfig(next) {
  cfg = next;
  syncControls();
  queued = next;
  sending ??= (async () => {
    while (queued) {
      const config = queued;
      queued = null;
      await ipc("set_overlay_config", { config }).catch(() => {});
    }
    sending = null;
  })();
}

function backdrop() {
  const run = snap.run;
  const stop = game.stops.find((entry) => entry.id === run.areaId);
  const part = game.parts.find((entry) => entry.from <= (run.level ?? 1) && (run.level ?? 1) <= entry.to);
  const key = stop?.artKey ?? part?.artKey;
  if (shotUrl) stage.style.backgroundImage = `url("${shotUrl}")`;
  else if (info.backdrop) stage.style.backgroundImage = 'url("/__dev/backdrop")';
  else stage.style.backgroundImage = key ? `url("/art/zones/${key}")` : "none";
}

function describe() {
  const run = snap.run;
  status.textContent = `${run.areaName ?? "No area yet"} · level ${run.level ?? "?"}${cfg.widgets?.item?.enabled ? " · item grades show in the Item widget while it is on" : ""}`;
}

let shotUrl = null;
function useScreenshot(file) {
  if (!file?.type?.startsWith("image/")) return;
  if (shotUrl) URL.revokeObjectURL(shotUrl);
  shotUrl = URL.createObjectURL(file);
  document.getElementById("shot-clear").hidden = false;
  backdrop();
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
  opacity.value = cfg.opacity ?? 0;
  fontScale.value = cfg.fontScale ?? 100;
  for (const input of [opacity, fontScale, dim]) input.nextElementSibling.value = input.value;
  edit.setAttribute("aria-pressed", String(Boolean(cfg.editMode)));
  for (const input of document.querySelectorAll("#widgets input[data-shown]")) input.checked = Boolean(cfg.widgets?.[input.dataset.shown]?.enabled);
  for (const input of document.querySelectorAll("#widgets input[data-ignore-clicks]")) input.checked = ignoresClicks(input.dataset.ignoreClicks, cfg.widgets?.[input.dataset.ignoreClicks]);
  describe();
}

function switchFor(label, dataset, onChange) {
  const input = Object.assign(document.createElement("input"), { type: "checkbox" });
  Object.assign(input.dataset, dataset);
  input.addEventListener("change", () => onChange(input.checked));
  const wrap = document.createElement("label");
  wrap.append(input, label);
  return wrap;
}

document.getElementById("widgets").append(...WIDGETS.map(({ id, label }) => {
  const row = document.createElement("div");
  row.className = "widget-row";
  row.append(
    switchFor(label, { shown: id }, (on) => setConfig(withWidget(cfg, id, { enabled: on }))),
    switchFor("Ignore clicks", { ignoreClicks: id }, (on) => setConfig(withWidget(cfg, id, { ignoreClicks: on }))));
  return row;
}));

for (const button of document.querySelectorAll("[data-moment]")) {
  button.addEventListener("click", () => post("/moment", { name: button.dataset.moment }));
}
document.getElementById("hotkey").addEventListener("click", () => post("/emit", { event: "wayofexile:hotkey-toast", payload: "Vendor regex copied" }));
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
document.getElementById("shot").addEventListener("change", (event) => useScreenshot(event.target.files[0]));
document.getElementById("shot-clear").addEventListener("click", (event) => {
  URL.revokeObjectURL(shotUrl);
  shotUrl = null;
  event.target.hidden = true;
  document.getElementById("shot").value = "";
  backdrop();
});
window.addEventListener("paste", (event) => useScreenshot([...event.clipboardData.files][0]));
window.addEventListener("dragover", (event) => event.preventDefault());
window.addEventListener("drop", (event) => {
  event.preventDefault();
  useScreenshot(event.dataTransfer.files[0]);
});
window.addEventListener("resize", fit);

new EventSource("/events").addEventListener("message", async (event) => {
  const data = JSON.parse(event.data);
  if (data.reload === "lab") location.reload();
  else if (data.reload === "state") {
    snap = await ipc("app_state");
    cfg = snap.overlay;
    syncControls();
    backdrop();
  } else if (data.event === "wayofexile:state") {
    snap = data.payload;
    if (!sending) cfg = snap.overlay;
    syncControls();
    backdrop();
  } else if (data.event === "wayofexile:overlay" && !sending) {
    cfg = data.payload;
    syncControls();
  }
});

if (info.backdrop) {
  document.getElementById("resolution").value = "3440x1440";
  dim.value = "0";
  stage.style.setProperty("--dim", 0);
}
syncControls();
fit();
backdrop();
frame.src = "/overlay.html";
