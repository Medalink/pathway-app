import { WIDGETS, errorText, tauriInvoke, tauriListen, indexGame, withWidget, createWidgetNode, fillWidget, placeWidgetNode, attachDrag } from "./shared.js";

const hud = document.getElementById("hud");
const editBar = document.getElementById("edit-bar");

let game = null;
let snap = null;
let cfg = null;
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
  document.body.hidden = !cfg.visible;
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
