import { WIDGETS, h, errorText, tauriInvoke, tauriListen, indexGame, withWidget, createWidgetNode, fillWidget, placeWidgetNode, attachDrag } from "./shared.js";

const hud = document.getElementById("hud");
const editBar = document.getElementById("edit-bar");
const ovToast = document.getElementById("ov-toast");

let game = null;
let snap = null;
let cfg = null;
let toastTimer = 0;
const nodes = new Map();

for (const widget of WIDGETS) {
  const node = createWidgetNode(widget.id, widget.label);
  nodes.set(widget.id, node);
  hud.append(node);
}

const drag = attachDrag(hud, {
  canDrag: () => Boolean(cfg?.editMode),
  reference: () => ({ w: window.innerWidth, h: window.innerHeight }),
  snapOn: () => Boolean(cfg?.snapGrid),
  onCommit: (id, x, y) => save(withWidget(cfg, id, { x, y })),
});

function report(cmd, err) {
  console.error(`${cmd}: ${errorText(err)}`);
}

function hideToast() {
  clearTimeout(toastTimer);
  toastTimer = 0;
  ovToast.hidden = true;
  ovToast.replaceChildren();
}

function effectiveVisible() {
  if (!cfg?.visible) return false;
  if (cfg.editMode) return true;
  if (cfg.autoHideUnfocused === false) return true;
  return snap?.run?.gameFocused !== false;
}

function showItemToast(grade) {
  if (!grade || !effectiveVisible() || cfg?.transientItemToast === false || cfg?.widgets?.item?.enabled) return;
  const tone = grade.verdict === "Upgrade" ? "success" : grade.verdict === "Low match" ? "danger" : "pending";
  const mods = (grade.matchedMods ?? []).slice(0, 4).map((mod) => h("li", { dataset: { matched: String(mod.matched) } }, mod.matched ? `${mod.actual || mod.target}` : `Missing: ${mod.target}`));
  ovToast.dataset.tone = tone;
  ovToast.replaceChildren(
    h("div", { class: "pw-ov-toast-head" },
      h("b", null, grade.name || grade.base),
      h("span", { class: "sd-badge", dataset: { tone } }, `${grade.verdict} ${grade.scorePct}%`)),
    h("p", { class: "pw-ov-toast-sub" }, [grade.base, grade.slot].filter(Boolean).join(" · ")),
    mods.length ? h("ul", { class: "pw-ov-toast-mods" }, ...mods) : null,
  );
  ovToast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, 6000);
}

function showStatusToast(message) {
  if (!message || !effectiveVisible()) return;
  ovToast.dataset.tone = "accent";
  ovToast.replaceChildren(h("p", { class: "pw-ov-toast-msg" }, String(message)));
  ovToast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, 2500);
}

async function save(next) {
  cfg = next;
  render();
  try {
    cfg = await tauriInvoke("set_overlay_config", { config: next });
  } catch (err) {
    report("set_overlay_config", err);
  }
  render();
}

function render() {
  if (!cfg) return;
  const shownWindow = effectiveVisible();
  document.body.hidden = !shownWindow;
  if (!shownWindow || cfg.widgets?.item?.enabled) hideToast();
  document.body.dataset.edit = String(Boolean(cfg.editMode));
  editBar.hidden = !cfg.editMode;
  hud.style.setProperty("--alpha", cfg.opacity / 100);
  for (const widget of WIDGETS) {
    const node = nodes.get(widget.id);
    const state = cfg.widgets?.[widget.id];
    const townAllowed = widget.id !== "vendor" || Boolean(cfg.editMode) || cfg.vendorTownOnly === false || Boolean(snap?.run?.inTown);
    const shown = Boolean(state?.enabled) && townAllowed;
    node.hidden = !shown;
    if (!shown) continue;
    if (!drag.isDragging(widget.id)) placeWidgetNode(node, state);
    if (snap && game) fillWidget(node, widget.id, snap, game);
  }
}

document.getElementById("lock-btn").addEventListener("click", async () => {
  try {
    cfg = await tauriInvoke("set_overlay_edit_mode", { editMode: false });
    render();
  } catch (err) {
    report("set_overlay_edit_mode", err);
  }
});

async function boot() {
  await tauriListen("wayofexile:state", (next) => {
    snap = next;
    cfg = next.overlay;
    render();
  });
  await tauriListen("wayofexile:overlay", (next) => {
    cfg = next;
    render();
  });
  await tauriListen("wayofexile:item-graded", (grade) => {
    if (snap) snap = { ...snap, lastGradedItem: grade };
    render();
    showItemToast(grade);
  });
  await tauriListen("wayofexile:hotkey-toast", (message) => {
    showStatusToast(message);
  });
  try {
    const [data, state] = await Promise.all([tauriInvoke("get_game_data"), tauriInvoke("app_state")]);
    game = indexGame(data);
    snap = state;
    cfg = state.overlay;
    render();
  } catch (err) {
    report("startup", err);
  }
}

boot();
