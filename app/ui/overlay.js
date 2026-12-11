import { WIDGETS, h, artIcon, ignoresClicks, tips, errorText, gemSteps, supportNames, stepLists, tauriInvoke, tauriListen, indexGame, withWidget, createWidgetNode, fillWidget, placeWidgetNode, attachDrag, applyOverlayStyle } from "./shared.js";
import { loadTreeModel, loadTreeSheet } from "./tree-loader.js";
import { createTreeRenderer } from "./tree-gl.js";
import { classIndexFor, ascendancyIdFor, attributeChoices, choiceName, nodeView } from "./tree-model.js";
import { nextPassiveRoute, planLevels } from "./tree-route.js";

const LEVEL_CARD_MS = 16000;
const ROUTE_SPEED = 650;
const ROUTE_DELAY = 0.7;
const TRAIL_FADE_DELAY = 0.9;
const RETURN_SECONDS = 1.6;
const MAX_TRAVEL_SECONDS = 4.5;
const CARD_MAX_TIER = 0.5;

const hud = document.getElementById("hud");
const editBar = document.getElementById("edit-bar");
const ovToast = document.getElementById("ov-toast");
const ovTip = document.getElementById("ov-tip");
const TIP_GAP = 8;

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
const gemCard = document.getElementById("gem-card");
let gemTimer = 0;
let gemShownIds = [];
let gemShownFor = null;
const GEM_CARD_ROWS = 4;
const BONUS_CARD_MS = 20000;
const BONUS_REPEAT_MS = 10 * 60 * 1000;
const bonusCard = document.getElementById("bonus-card");
let bonusTimer = 0;
let bonusShownStop = null;
let bonusPending = null;
let areaSeen = null;
const bonusRemindedAt = new Map();
let cursor = null;
let cursorCaptured = false;
let tipTarget = null;
const trialCard = document.getElementById("trial-card");
let trialTimer = 0;
let trialPending = null;
const trialRemindedAt = new Map();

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

const holds = (rect, point) => point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom;

function clickableWidgetAt(point) {
  for (const widget of WIDGETS) {
    const node = nodes.get(widget.id);
    if (node.hidden || ignoresClicks(widget.id, cfg?.widgets?.[widget.id])) continue;
    if (holds(node.getBoundingClientRect(), point)) return node;
  }
  return null;
}

function tipTargetIn(widgetNode, point) {
  return [...widgetNode.querySelectorAll("*")].findLast((node) => tips.has(node) && holds(node.getBoundingClientRect(), point)) ?? null;
}

function setCursorCapture(capture) {
  if (capture === cursorCaptured) return;
  cursorCaptured = capture;
  tauriInvoke("set_overlay_cursor_capture", { capture }).catch((err) => report("set_overlay_cursor_capture", err));
}

function placeTip(target) {
  const anchor = target.getBoundingClientRect();
  const box = ovTip.getBoundingClientRect();
  const left = Math.min(Math.max(TIP_GAP, anchor.left + anchor.width / 2 - box.width / 2), window.innerWidth - box.width - TIP_GAP);
  const above = anchor.top - box.height - TIP_GAP;
  const top = above >= TIP_GAP ? above : Math.min(anchor.bottom + TIP_GAP, window.innerHeight - box.height - TIP_GAP);
  ovTip.style.left = `${Math.round(left)}px`;
  ovTip.style.top = `${Math.round(top)}px`;
}

function showTip(target) {
  if (target === tipTarget) return;
  tipTarget = target;
  if (!target) {
    ovTip.hidden = true;
    ovTip.replaceChildren();
    return;
  }
  ovTip.replaceChildren(...tips.get(target)());
  ovTip.hidden = false;
  placeTip(target);
}

function trackCursor(point) {
  cursor = point;
  const widget = point && cfg && !cfg.editMode && effectiveVisible() ? clickableWidgetAt(point) : null;
  const target = widget ? tipTargetIn(widget, point) : null;
  setCursorCapture(Boolean(target));
  showTip(target);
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
  const choices = attributeChoices(model, build);
  const name = (index) => {
    const base = (model.nodes[index] && nodeView(model, index, ascendancy).name) || "Passive";
    const choice = choiceName(choices.get(index));
    return choice ? `${base}: ${choice}` : base;
  };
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
      lvlRenderer = createTreeRenderer(canvas, model, { loadSheet: loadTreeSheet, onRestore: hideLevelCard, maxTier: CARD_MAX_TIER });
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
  lvlRenderer.setChoices(choices);
  const attachAt = route.route.indexOf(route.attach);
  lvlRenderer.setNodeStates([...route.allocated], route.route.slice(attachAt + 1));
  lvlRenderer.clearEffects();
  lvlRenderer.setFocus([...route.allocated, ...route.route, ...route.later]);
  lvlRenderer.highlight(route.later, { color: "#7aa7ff", alpha: 0.45 });
  if (!route.route.includes(route.last)) lvlRenderer.highlight([route.last], { color: "#ffffff", alpha: 0.6 });
  lvlRenderer.fit([route.last], { padding: 28, maxZoom: 0.8 });
  const pick = route.route.slice(0, attachAt + 2);
  const travel = lvlRenderer.animatePath(route.route, { color: "#ffcf6b", speed: ROUTE_SPEED, delay: ROUTE_DELAY, keep: pick.length, fadeDelay: TRAIL_FADE_DELAY, maxTravel: MAX_TRAVEL_SECONDS });
  lvlRenderer.fit([...route.route, route.last], { padding: 28, maxZoom: 0.5, duration: ROUTE_DELAY + travel * 0.9 });
  if (pick.length < route.route.length) {
    lvlRenderer.fit(pick, { padding: 40, maxZoom: 0.8, duration: RETURN_SECONDS, delay: ROUTE_DELAY + travel + TRAIL_FADE_DELAY });
  }
}

function hideGemCard() {
  clearTimeout(gemTimer);
  gemTimer = 0;
  gemShownIds = [];
  gemShownFor = null;
  gemCard.hidden = true;
}

function gemOwner(state) {
  return `${state?.run?.characterName ?? ""}|${state?.activeBuild?.id ?? ""}`;
}

function gemCardEnabled() {
  return cfg?.levelUpGemCard !== false && effectiveVisible();
}

function showGemCard(state, fromLevel) {
  const level = state.run.level;
  const pending = gemSteps(state);
  const unlocked = pending.filter(({ step }) => step.level > fromLevel && step.level <= level);
  if (!unlocked.length) return;
  const earlier = pending.filter(({ step, due }) => due && step.level <= fromLevel).length;
  const next = pending.find(({ due }) => !due);
  document.getElementById("gem-title").textContent = `Level ${level}: ${unlocked.length === 1 ? "new gem" : `${unlocked.length} new gems`}`;
  document.getElementById("gem-list").replaceChildren(...unlocked.slice(0, GEM_CARD_ROWS).map(({ step }) => {
    const supports = supportNames(step);
    return h("li", null,
      artIcon(step.artKey, "pw-gem-icon"),
      h("div", { class: "pw-gem-text" },
        h("b", null, step.title),
        supports.length ? h("span", null, `Link ${supports.join(", ")}`) : null));
  }));
  const parts = [];
  if (unlocked.length > GEM_CARD_ROWS) parts.push(`${unlocked.length - GEM_CARD_ROWS} more due now`);
  if (earlier) parts.push(`${earlier} earlier ${earlier === 1 ? "gem is" : "gems are"} still due`);
  if (next) parts.push(`Next: ${next.step.title} at level ${next.step.level}`);
  const note = document.getElementById("gem-note");
  note.textContent = parts.join(". ");
  note.hidden = parts.length === 0;
  gemShownIds = unlocked.map(({ step }) => step.id);
  gemShownFor = gemOwner(state);
  gemCard.hidden = false;
  clearTimeout(gemTimer);
  gemTimer = setTimeout(hideGemCard, LEVEL_CARD_MS);
}

function hideBonusCard() {
  clearTimeout(bonusTimer);
  bonusTimer = 0;
  bonusShownStop = null;
  bonusCard.hidden = true;
}

function zoneBonus(state) {
  const run = state?.run ?? {};
  if (!run.areaId) return null;
  return (run.campaignBonuses ?? []).find((bonus) => bonus.status !== "earned" && (bonus.stopId === run.areaId || (run.areaName && bonus.areaName === run.areaName))) ?? null;
}

const bonusKey = (state, bonus) => `${state?.run?.characterName ?? ""}|${bonus.stopId}`;

function showBonusCard(state, bonus) {
  document.getElementById("bonus-title").textContent = `Campaign bonus in ${bonus.areaName}`;
  document.getElementById("bonus-reward").textContent = bonus.reward;
  const choices = game?.stopById?.get(bonus.stopId)?.choices ?? [];
  const choiceList = document.getElementById("bonus-choices");
  choiceList.replaceChildren(...choices.map((choice) => Object.assign(document.createElement("li"), { textContent: choice })));
  choiceList.hidden = choices.length === 0;
  const note = document.getElementById("bonus-how");
  note.textContent = bonus.boss ?? "";
  note.hidden = !bonus.boss;
  bonusShownStop = bonus.stopId;
  bonusRemindedAt.set(bonusKey(state, bonus), Date.now());
  bonusCard.hidden = false;
  clearTimeout(bonusTimer);
  bonusTimer = setTimeout(hideBonusCard, BONUS_CARD_MS);
}

function showPendingBonus(state) {
  if (!bonusPending || !game || cfg?.zoneBonusReminder === false || !effectiveVisible()) return;
  const bonus = zoneBonus(state);
  if (!bonus || bonusKey(state, bonus) !== bonusPending) {
    bonusPending = null;
    return;
  }
  bonusPending = null;
  showBonusCard(state, bonus);
}

function hideTrialCard() {
  clearTimeout(trialTimer);
  trialTimer = 0;
  trialCard.hidden = true;
}

const trialEnabled = () => cfg?.ascensionReminder !== false && effectiveVisible();
const openTrials = (state) => state?.run?.ascensionTrials ?? [];

function showTrialCard(state) {
  const trials = openTrials(state);
  document.getElementById("trial-list").replaceChildren(
    ...trials.map((trial) => Object.assign(document.createElement("li"), { textContent: `${trial.areaName} · ${trial.group} · level ${trial.level}` })),
  );
  trialRemindedAt.set(state?.run?.characterName ?? "", Date.now());
  trialCard.hidden = false;
  clearTimeout(trialTimer);
  trialTimer = setTimeout(hideTrialCard, BONUS_CARD_MS);
}

function showPendingTrial(state) {
  if (trialPending == null || !trialEnabled()) return;
  const name = state?.run?.characterName ?? "";
  if (trialPending !== name || !state?.run?.inTown || !openTrials(state).length) {
    trialPending = null;
    return;
  }
  trialPending = null;
  showTrialCard(state);
}

function watchTrials(state, previous) {
  if (!trialCard.hidden && !openTrials(state).length) hideTrialCard();
  const run = state?.run ?? {};
  if (!previous || !run.areaId || (previous.areaId === run.areaId && previous.name === run.characterName)) return;
  if (!trialCard.hidden && !run.inTown) hideTrialCard();
  trialPending = null;
  if (!run.inTown || !openTrials(state).length) return;
  const last = trialRemindedAt.get(run.characterName ?? "");
  if (last != null && Date.now() - last < BONUS_REPEAT_MS) return;
  trialPending = run.characterName ?? "";
  showPendingTrial(state);
}

function watchArea(state) {
  const areaId = state?.run?.areaId ?? null;
  const name = state?.run?.characterName ?? null;
  const previous = areaSeen;
  areaSeen = { name, areaId };
  watchTrials(state, previous);
  const here = zoneBonus(state);
  if (bonusShownStop != null && here?.stopId !== bonusShownStop) hideBonusCard();
  if (!previous || !areaId || (previous.areaId === areaId && previous.name === name)) return;
  bonusPending = null;
  if (!here) return;
  const last = bonusRemindedAt.get(bonusKey(state, here));
  if (last != null && Date.now() - last < BONUS_REPEAT_MS) return;
  bonusPending = bonusKey(state, here);
  showPendingBonus(state);
}

function watchLevel(state) {
  const name = state?.run?.characterName ?? null;
  const level = state?.run?.level;
  const previous = levelSeen;
  levelSeen = { name, level };
  if (lvlShownNext != null && (state?.allocatedPassiveGraphIds ?? []).includes(lvlShownNext)) hideLevelCard();
  if (gemShownFor != null && gemShownFor !== gemOwner(state)) hideGemCard();
  if (gemShownIds.length) {
    const { stateOf } = stepLists(state);
    const steps = new Map((state?.activeBuild?.steps ?? []).map((step) => [step.id, step]));
    if (gemShownIds.every((id) => !steps.has(id) || stateOf(steps.get(id)) === "done")) hideGemCard();
  }
  if (!previous || !name || previous.name !== name) return;
  if (!Number.isFinite(level) || !Number.isFinite(previous.level) || level <= previous.level) return;
  if (levelCardEnabled(state)) showLevelCard(state);
  if (gemCardEnabled()) showGemCard(state, previous.level);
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
  if ((!shownWindow || cfg.levelUpGemCard === false) && !gemCard.hidden) hideGemCard();
  if ((!shownWindow || cfg.zoneBonusReminder === false) && !bonusCard.hidden) {
    if (!shownWindow && cfg.zoneBonusReminder !== false && snap) {
      const bonus = zoneBonus(snap);
      if (bonus) {
        bonusRemindedAt.delete(bonusKey(snap, bonus));
        bonusPending = bonusKey(snap, bonus);
      }
    }
    hideBonusCard();
  }
  if ((!shownWindow || cfg.ascensionReminder === false) && !trialCard.hidden) {
    if (!shownWindow && cfg.ascensionReminder !== false && snap?.run?.inTown) {
      trialRemindedAt.delete(snap.run.characterName ?? "");
      trialPending = snap.run.characterName ?? "";
    }
    hideTrialCard();
  }
  if (shownWindow && snap) showPendingBonus(snap);
  if (shownWindow && snap) showPendingTrial(snap);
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
    if (snap && game) fillWidget(node, widget.id, { ...snap, overlay: cfg }, game);
  }
  if (tipTarget && !tipTarget.isConnected) showTip(null);
  trackCursor(cursor);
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
    watchArea(next);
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
  await tauriListen("wayofexile:overlay-cursor", trackCursor);
  document.addEventListener("mousemove", (event) => trackCursor({ x: event.clientX, y: event.clientY }));
  await tauriListen("wayofexile:hotkey-toast", (message) => {
    showStatusToast(message);
  });
  try {
    const [data, state] = await Promise.all([tauriInvoke("get_game_data"), tauriInvoke("app_state")]);
    game = indexGame(data);
    snap = state;
    cfg = state.overlay;
    levelSeen ??= { name: state.run?.characterName ?? null, level: state.run?.level };
    areaSeen ??= { name: state.run?.characterName ?? null, areaId: state.run?.areaId ?? null };
    render();
    if (levelCardEnabled(state)) loadTreeModel();
  } catch (err) {
    report("startup", err);
  }
}

boot();
