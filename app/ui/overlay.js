import { WIDGETS, h, errorText, tauriInvoke, tauriListen, indexGame, withWidget, createWidgetNode, fillWidget, placeWidgetNode, attachDrag, applyOverlayStyle } from "./shared.js";
import { forgetTreeModel, loadTreeModel, loadTreeSheet } from "./tree-loader.js";
import { createTreeRenderer } from "./tree-gl.js";
import { classIndexFor, ascendancyIdFor, nodeView } from "./tree-model.js";
import { nextPassiveRoute, planLevels } from "./tree-route.js";

const LEVEL_CARD_MS = 16000;
const ROUTE_SPEED = 1500;

const hud = document.getElementById("hud");
const editBar = document.getElementById("edit-bar");
const ovToast = document.getElementById("ov-toast");

let game = null;
let snap = null;
let cfg = null;
let toastTimer = 0;
const nodes = new Map();
const lvlCard = document.getElementById("lvl-card");
let levelSeen = null;
let lvlTimer = 0;
let lvlRenderer = null;
let lvlShownNext = null;
let lvlRequest = 0;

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

function hideLevelCard() {
  clearTimeout(lvlTimer);
  lvlTimer = 0;
  lvlShownNext = null;
  lvlCard.hidden = true;
  lvlRenderer?.destroy();
  lvlRenderer = null;
}

function levelCardEnabled(state) {
  return cfg?.levelUpPassiveCard !== false && effectiveVisible() && (state?.activeBuild?.passiveGraphIds?.length ?? 0) > 0;
}

async function showLevelCard(state) {
  const request = ++lvlRequest;
  const model = await loadTreeModel();
  if (!model || request !== lvlRequest || !levelCardEnabled(state)) return;
  const build = state.activeBuild;
  const run = state.run ?? {};
  const isAscendancy = (id) => {
    const index = model.bySkill.get(id);
    return index !== undefined && Boolean(model.nodes[index].ascendancy);
  };
  const classIndex = classIndexFor(model, build.ascendancy) ?? classIndexFor(model, run.characterClass);
  const route = nextPassiveRoute(model, {
    allocatedSkills: state.allocatedPassiveGraphIds ?? [],
    plannedSkills: build.passiveGraphIds,
    levels: planLevels(build, isAscendancy),
    classIndex,
    lastKey: run.allocatedPassiveIds?.at(-1) ?? null,
  });
  if (!route) return;

  const ascendancy = ascendancyIdFor(model, build.ascendancy);
  const name = (index) => (model.nodes[index] && nodeView(model, index, ascendancy).name) || "Passive";
  const lastNode = model.nodes[route.last];
  document.getElementById("lvl-title").textContent = Number.isFinite(run.level) ? `Level ${run.level}` : "Level up";
  document.getElementById("lvl-last").textContent = lastNode?.kind === "classStart" ? "Class start" : name(route.last);
  document.getElementById("lvl-next").textContent = name(route.next);
  const note = document.getElementById("lvl-note");
  const later = route.later.map(name);
  const parts = [];
  if (route.target !== route.next) parts.push(`Heading to ${name(route.target)}, ${route.travel} points away`);
  if (later.length) parts.push(`Then ${later.join(", ")}`);
  note.textContent = parts.join(". ");
  note.hidden = parts.length === 0;
  lvlShownNext = model.nodes[route.next].skill;
  lvlCard.hidden = false;
  clearTimeout(lvlTimer);
  lvlTimer = setTimeout(hideLevelCard, LEVEL_CARD_MS);

  const canvas = document.getElementById("lvl-tree");
  if (!lvlRenderer) {
    try {
      lvlRenderer = createTreeRenderer(canvas, model, { loadSheet: loadTreeSheet, onRestore: hideLevelCard });
    } catch (err) {
      canvas.hidden = true;
      report("level card tree", err);
      return;
    }
  }
  canvas.hidden = false;
  const className = classIndex == null ? null : model.classes[classIndex].name;
  lvlRenderer.setCenterClass(className);
  lvlRenderer.setAscendancy(ascendancy);
  const attachAt = route.route.indexOf(route.attach);
  lvlRenderer.setNodeStates([...route.allocated], route.route.slice(attachAt + 1));
  lvlRenderer.clearEffects();
  lvlRenderer.setFocus([...route.allocated, ...route.route, ...route.later]);
  lvlRenderer.highlight(route.later, { color: "#7aa7ff", alpha: 0.45 });
  if (!route.route.includes(route.last)) lvlRenderer.highlight([route.last], { color: "#ffffff", alpha: 0.6 });
  lvlRenderer.fit([...route.route, route.last], { padding: 28, maxZoom: 0.5 });
  lvlRenderer.animatePath(route.route, { color: "#ffcf6b", speed: ROUTE_SPEED, delay: 0.25 });
}

function watchLevel(state) {
  const name = state?.run?.characterName ?? null;
  const level = state?.run?.level;
  const previous = levelSeen;
  levelSeen = { name, level };
  if (lvlShownNext != null && (state?.allocatedPassiveGraphIds ?? []).includes(lvlShownNext)) hideLevelCard();
  if (!previous || !name || previous.name !== name) return;
  if (!Number.isFinite(level) || !Number.isFinite(previous.level) || level <= previous.level) return;
  if (levelCardEnabled(state)) showLevelCard(state);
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
  if ((!shownWindow || cfg.levelUpPassiveCard === false) && !lvlCard.hidden) hideLevelCard();
  document.body.dataset.edit = String(Boolean(cfg.editMode));
  editBar.hidden = !cfg.editMode;
  applyOverlayStyle(hud, cfg);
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
    watchLevel(next);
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
  await tauriListen("wayofexile:art-ready", (event) => {
    if (event?.kind !== "tree") return;
    lvlRequest += 1;
    hideLevelCard();
    forgetTreeModel();
    if (levelCardEnabled(snap)) loadTreeModel();
  });
  await tauriListen("wayofexile:hotkey-toast", (message) => {
    showStatusToast(message);
  });
  try {
    const [data, state] = await Promise.all([tauriInvoke("get_game_data"), tauriInvoke("app_state")]);
    game = indexGame(data);
    snap = state;
    cfg = state.overlay;
    levelSeen ??= { name: state.run?.characterName ?? null, level: state.run?.level };
    render();
    if (levelCardEnabled(state)) loadTreeModel();
  } catch (err) {
    report("startup", err);
  }
}

boot();
