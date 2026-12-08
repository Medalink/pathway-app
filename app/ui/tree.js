import { h, finite } from "./shared.js";

const ASCENDANCY_LEVELS = [20, 20, 30, 30, 45, 45, 60, 60];
const NODE_RADIUS = { start: 18, keystone: 15, notable: 11, jewel: 10, small: 6 };

const $ = (id) => document.getElementById(id);

function clamp(value, lo, hi) {
  return Math.max(lo, Math.min(hi, value));
}

export function createTreeController({ call, applySnapshot, toast }) {
  let graph = null;
  let byId = new Map();
  let edges = [];
  let loading = false;
  let snap = null;
  let scrubLevel = 1;
  let userScrubbed = false;
  let buildOnly = false;
  let searchQuery = "";
  let selectedId = null;
  let hoveredId = null;
  let fitDoneForBuild = null;
  let mounted = false;
  let inspSig = "";
  let dueSig = "";
  let extraSig = "";
  let pendingFocusId = null;

  const cam = { x: 0, y: 0, zoom: 0.08 };
  const drag = { active: false, moved: false, startX: 0, startY: 0, camX: 0, camY: 0 };

  let planLevelById = new Map();
  let allocatedSet = new Set();
  let searchMatches = new Set();

  function isVisible() {
    const page = $("tree");
    return Boolean(page && !page.hidden);
  }

  function setGraph(next) {
    graph = next && Array.isArray(next.nodes) && next.nodes.length ? next : null;
    byId = new Map();
    edges = [];
    if (graph) {
      for (const node of graph.nodes) byId.set(node.id, node);
      const seen = new Set();
      for (const node of graph.nodes) {
        for (const target of node.out ?? []) {
          if (!byId.has(target)) continue;
          const a = Math.min(node.id, target);
          const b = Math.max(node.id, target);
          const key = `${a}:${b}`;
          if (seen.has(key)) continue;
          seen.add(key);
          edges.push([a, b]);
        }
      }
    }
    rebuildDerived();
    updateSearch();
    if (isVisible()) {
      syncUi();
      if (graph) {
        if (pendingFocusId != null && byId.has(pendingFocusId)) {
          const id = pendingFocusId;
          pendingFocusId = null;
          focusNode(id);
          return;
        }
        const buildId = snap?.activeBuild?.id ?? "";
        if (fitDoneForBuild !== buildId || cam.zoom === 0.08) {
          if (fitBuildOrAll()) fitDoneForBuild = buildId;
        }
      }
      draw();
    }
  }

  function rebuildDerived() {
    planLevelById = new Map();
    const build = snap?.activeBuild;
    const ids = build?.passiveGraphIds ?? [];
    const cap = clamp(Number(build?.passivePlanCap) || 80, 2, 100);
    const total = ids.length;
    let ascSlot = 0;
    for (let i = 0; i < total; i += 1) {
      const id = ids[i];
      const node = byId.get(id);
      let level;
      if (node?.ascendancy) {
        level = ASCENDANCY_LEVELS[ascSlot] ?? cap;
        ascSlot += 1;
      } else if (total <= 1) {
        level = 1;
      } else {
        level = clamp(1 + Math.floor((i * (cap - 1)) / (total - 1)), 1, 100);
      }
      planLevelById.set(id, level);
    }
    for (const step of build?.steps ?? []) {
      if (step.kind === "passive" && finite(step.passiveGraphId)) {
        planLevelById.set(step.passiveGraphId, clamp(step.level, 1, 100));
      }
    }
    allocatedSet = new Set(snap?.allocatedPassiveGraphIds ?? []);
  }

  function updateSearch() {
    searchMatches = new Set();
    const q = searchQuery.trim().toLowerCase();
    if (!q || !graph) return;
    for (const node of graph.nodes) {
      if (node.name.toLowerCase().includes(q)
        || (node.ascendancy && node.ascendancy.toLowerCase().includes(q))
        || (node.stats ?? []).some((line) => line.toLowerCase().includes(q))) {
        searchMatches.add(node.id);
      }
    }
  }

  function canvasMetrics() {
    const canvas = $("tr-canvas");
    const rect = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const width = Math.round(rect.width);
    const height = Math.round(rect.height);
    if (width >= 1 && height >= 1) {
      const pw = Math.round(width * dpr);
      const ph = Math.round(height * dpr);
      if (canvas.width !== pw || canvas.height !== ph) {
        canvas.width = pw;
        canvas.height = ph;
      }
    }
    return { canvas, width, height, dpr };
  }

  function worldToScreen(wx, wy, width, height) {
    return [
      (wx - cam.x) * cam.zoom + width / 2,
      (wy - cam.y) * cam.zoom + height / 2,
    ];
  }

  function screenToWorld(sx, sy, width, height) {
    return [
      (sx - width / 2) / cam.zoom + cam.x,
      (sy - height / 2) / cam.zoom + cam.y,
    ];
  }

  function fitNodes(nodeList) {
    const { width, height } = canvasMetrics();
    if (!nodeList.length || width < 10 || height < 10) return false;
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const node of nodeList) {
      if (node.x < minX) minX = node.x;
      if (node.y < minY) minY = node.y;
      if (node.x > maxX) maxX = node.x;
      if (node.y > maxY) maxY = node.y;
    }
    const spanX = Math.max(240, maxX - minX);
    const spanY = Math.max(240, maxY - minY);
    const pad = 0.82;
    cam.x = (minX + maxX) / 2;
    cam.y = (minY + maxY) / 2;
    cam.zoom = clamp(Math.min((width * pad) / spanX, (height * pad) / spanY), 0.015, 0.85);
    draw();
    return true;
  }

  function fitBuildOrAll() {
    if (!graph) return false;
    const focus = [];
    for (const id of planLevelById.keys()) {
      const node = byId.get(id);
      if (node) focus.push(node);
    }
    for (const id of allocatedSet) {
      const node = byId.get(id);
      if (node && !planLevelById.has(id)) focus.push(node);
    }
    return focus.length ? fitNodes(focus) : fitNodes(graph.nodes);
  }

  function focusNode(id) {
    const node = byId.get(id);
    if (!node) {
      pendingFocusId = id;
      ensureLoaded(false);
      return;
    }
    selectedId = id;
    fitDoneForBuild = snap?.activeBuild?.id ?? "";
    cam.x = node.x;
    cam.y = node.y;
    if (cam.zoom < 0.22) cam.zoom = 0.28;
    renderInspector();
    draw();
  }

  function nodeState(id) {
    const allocated = allocatedSet.has(id);
    const planLevel = planLevelById.get(id) ?? null;
    if (allocated && (planLevel != null || planLevelById.size === 0)) return "alloc-plan";
    if (allocated) return "alloc-extra";
    if (planLevel != null && planLevel <= scrubLevel) return "due";
    if (planLevel != null) return "later";
    return "idle";
  }

  function nodeVisible(node) {
    if (!buildOnly) return true;
    return planLevelById.has(node.id) || allocatedSet.has(node.id) || searchMatches.has(node.id);
  }

  function draw() {
    if (!mounted || !isVisible()) return;
    const { canvas, width, height, dpr } = canvasMetrics();
    if (width < 1 || height < 1) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.fillStyle = "#0b0e14";
    ctx.fillRect(0, 0, width, height);

    const grad = ctx.createRadialGradient(width / 2, height / 2, 40, width / 2, height / 2, Math.max(width, height) * 0.72);
    grad.addColorStop(0, "rgba(0, 212, 255, 0.05)");
    grad.addColorStop(1, "rgba(0, 0, 0, 0.35)");
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, width, height);

    if (!graph) {
      ctx.restore();
      return;
    }

    const padPx = 48;
    for (const [aId, bId] of edges) {
      const a = byId.get(aId);
      const b = byId.get(bId);
      if (!a || !b) continue;
      if (buildOnly && (!nodeVisible(a) || !nodeVisible(b))) continue;
      const [ax, ay] = worldToScreen(a.x, a.y, width, height);
      const [bx, by] = worldToScreen(b.x, b.y, width, height);
      if ((ax < -padPx && bx < -padPx) || (ax > width + padPx && bx > width + padPx)
        || (ay < -padPx && by < -padPx) || (ay > height + padPx && by > height + padPx)) {
        continue;
      }
      const aAlloc = allocatedSet.has(aId);
      const bAlloc = allocatedSet.has(bId);
      const aPlan = planLevelById.get(aId);
      const bPlan = planLevelById.get(bId);
      let stroke = "rgba(148, 163, 184, 0.14)";
      let lw = 1;
      if (aAlloc && bAlloc) {
        stroke = "rgba(52, 211, 153, 0.85)";
        lw = 2.8;
      } else if (aPlan != null && bPlan != null && aPlan <= scrubLevel && bPlan <= scrubLevel) {
        stroke = "rgba(0, 212, 255, 0.78)";
        lw = 2.4;
      } else if (aPlan != null && bPlan != null) {
        stroke = "rgba(251, 191, 36, 0.42)";
        lw = 1.9;
      } else if (aAlloc || bAlloc) {
        stroke = "rgba(52, 211, 153, 0.32)";
        lw = 1.5;
      }
      ctx.beginPath();
      ctx.moveTo(ax, ay);
      ctx.lineTo(bx, by);
      ctx.strokeStyle = stroke;
      ctx.lineWidth = lw;
      ctx.stroke();
    }

    const labels = [];
    for (const node of graph.nodes) {
      if (!nodeVisible(node)) continue;
      const [sx, sy] = worldToScreen(node.x, node.y, width, height);
      if (sx < -padPx || sx > width + padPx || sy < -padPx || sy > height + padPx) continue;

      const state = nodeState(node.id);
      const baseR = NODE_RADIUS[node.kind] ?? 6;
      const screenR = clamp(baseR * cam.zoom * 2.1, state === "idle" ? 2.2 : 4.2, 22);

      let fill = "#1e2633";
      let stroke = "#3a4556";
      let sw = 1;
      if (state === "alloc-plan") {
        fill = "#10b981";
        stroke = "#a7f3d0";
        sw = 2;
      } else if (state === "alloc-extra") {
        fill = "#ef4444";
        stroke = "#fecaca";
        sw = 2;
      } else if (state === "due") {
        fill = "#00d4ff";
        stroke = "#cffafe";
        sw = 2.2;
      } else if (state === "later") {
        fill = "#d97706";
        stroke = "#fde68a";
        sw = 1.6;
      }

      if (state === "due") {
        ctx.beginPath();
        ctx.arc(sx, sy, screenR + 4.5, 0, Math.PI * 2);
        ctx.fillStyle = "rgba(0, 212, 255, 0.22)";
        ctx.fill();
      }

      ctx.beginPath();
      if (node.kind === "keystone") {
        ctx.moveTo(sx, sy - screenR * 1.15);
        ctx.lineTo(sx + screenR * 1.15, sy);
        ctx.lineTo(sx, sy + screenR * 1.15);
        ctx.lineTo(sx - screenR * 1.15, sy);
        ctx.closePath();
      } else if (node.kind === "jewel") {
        ctx.rect(sx - screenR * 0.85, sy - screenR * 0.85, screenR * 1.7, screenR * 1.7);
      } else {
        ctx.arc(sx, sy, screenR, 0, Math.PI * 2);
      }
      ctx.fillStyle = fill;
      ctx.fill();
      ctx.strokeStyle = stroke;
      ctx.lineWidth = sw;
      ctx.stroke();

      if (searchMatches.has(node.id)) {
        ctx.beginPath();
        ctx.arc(sx, sy, screenR + 6, 0, Math.PI * 2);
        ctx.strokeStyle = "#facc15";
        ctx.lineWidth = 2.4;
        ctx.stroke();
      }

      if (node.id === selectedId || node.id === hoveredId) {
        ctx.beginPath();
        ctx.arc(sx, sy, screenR + 4, 0, Math.PI * 2);
        ctx.strokeStyle = node.id === selectedId ? "#ffffff" : "rgba(255, 255, 255, 0.65)";
        ctx.lineWidth = node.id === selectedId ? 2.4 : 1.5;
        ctx.stroke();
      }

      const showLabel = node.name && (
        node.id === selectedId
        || node.id === hoveredId
        || (searchMatches.has(node.id) && searchMatches.size <= 35)
        || (cam.zoom >= 0.22 && (node.kind === "keystone" || node.kind === "notable"))
        || (cam.zoom >= 0.11 && (node.kind === "keystone" || node.kind === "notable") && state !== "idle")
      );
      if (showLabel) {
        labels.push({ sx, sy: sy - screenR - 8, text: node.name, strong: node.id === selectedId || node.id === hoveredId });
      }
    }

    if (labels.length) {
      ctx.font = "600 12px Inter, system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.textBaseline = "bottom";
      for (const item of labels.slice(0, 80)) {
        const tw = ctx.measureText(item.text).width;
        ctx.fillStyle = item.strong ? "rgba(11, 14, 20, 0.94)" : "rgba(11, 14, 20, 0.78)";
        ctx.fillRect(item.sx - tw / 2 - 5, item.sy - 15, tw + 10, 17);
        ctx.fillStyle = item.strong ? "#ffffff" : "#e2e8f0";
        ctx.fillText(item.text, item.sx, item.sy - 1);
      }
    }

    ctx.restore();
  }

  function hitTest(clientX, clientY) {
    if (!graph) return null;
    const { canvas, width, height } = canvasMetrics();
    if (width < 1 || height < 1) return null;
    const rect = canvas.getBoundingClientRect();
    const sx = clientX - rect.left;
    const sy = clientY - rect.top;
    let best = null;
    let bestDist = Infinity;
    for (const node of graph.nodes) {
      if (!nodeVisible(node)) continue;
      const [nx, ny] = worldToScreen(node.x, node.y, width, height);
      const r = clamp((NODE_RADIUS[node.kind] ?? 6) * cam.zoom * 2.1, 6, 24) + 6;
      const d = Math.hypot(nx - sx, ny - sy);
      if (d <= r && d < bestDist) {
        best = node;
        bestDist = d;
      }
    }
    return best;
  }

  function renderInspector() {
    const box = $("tr-inspector");
    if (!box) return;
    const node = selectedId != null ? byId.get(selectedId) : null;
    const allocated = node ? allocatedSet.has(node.id) : false;
    const planLevel = node ? (planLevelById.get(node.id) ?? null) : null;
    const nextSig = node ? `${node.id}|${allocated}|${planLevel}|${scrubLevel}` : "none";
    if (nextSig === inspSig) return;
    inspSig = nextSig;

    if (!node) {
      box.replaceChildren(h("p", { class: "pw-empty" }, "Click any passive node on the tree to inspect stats or mark it allocated."));
      return;
    }
    const badges = [
      h("span", { class: "sd-badge", dataset: { tone: node.kind === "keystone" ? "accent" : node.kind === "notable" ? "pending" : "neutral" } }, node.kind),
    ];
    if (node.ascendancy) {
      badges.push(h("span", { class: "sd-badge", dataset: { tone: "accent" } }, node.ascendancy));
    }
    if (planLevel != null) {
      badges.push(h("span", { class: "sd-badge", dataset: { tone: planLevel <= scrubLevel ? "accent" : "neutral" } }, `Planned Lv ${planLevel}`));
    }
    badges.push(h("span", { class: "sd-badge", dataset: { tone: allocated ? "success" : "neutral" } }, allocated ? "Allocated" : "Not allocated"));

    const stats = (node.stats ?? []).length
      ? h("ul", { class: "tr-stats" }, node.stats.map((line) => h("li", null, line)))
      : h("p", { class: "pw-empty" }, "Travel or class start node.");

    box.replaceChildren(
      h("div", { class: "tr-insp-head" }, h("b", null, node.name || `Node #${node.id}`), h("span", { class: "jx-mono tr-node-id" }, `#${node.id}`)),
      h("div", { class: "tr-badges" }, ...badges),
      stats,
      h("div", { class: "sd-actions" },
        h("button", {
          class: allocated ? "sd-btn" : "sd-btn sd-btn-primary",
          type: "button",
          id: "tr-toggle-alloc",
          onclick: () => toggleNode(node.id, !allocated),
        }, allocated ? "Mark unallocated" : "Mark allocated"),
      ),
    );
  }

  async function toggleNode(graphId, allocated) {
    const next = await call("toggle_passive_node", { graphId, allocated });
    if (next) {
      applySnapshot(next);
      toast(allocated ? "Passive marked allocated" : "Passive marked unallocated", { tone: "success" });
    }
  }

  function syncUi() {
    if (!mounted || !isVisible()) return;
    const empty = $("tr-empty");
    if (empty) {
      empty.hidden = Boolean(graph);
      const msg = $("tr-empty-msg");
      if (msg) {
        msg.textContent = loading
          ? "Loading Path of Exile 2 passive tree graph..."
          : "Passive tree coordinates are downloading from official PoE2 data. Click Reload once online, or enable official PoE2 icons in Settings.";
      }
    }

    const scrubEl = $("tr-lvl");
    if (scrubEl && document.activeElement !== scrubEl) scrubEl.value = String(scrubLevel);
    const lvlReadout = $("tr-lvl-val");
    if (lvlReadout) lvlReadout.textContent = `Lv ${scrubLevel}`;

    const totalPlan = planLevelById.size;
    let dueTotal = 0;
    let allocInPlan = 0;
    const dueMissing = [];
    for (const [id, lvl] of planLevelById.entries()) {
      const alloc = allocatedSet.has(id);
      if (alloc) allocInPlan += 1;
      if (lvl <= scrubLevel) {
        dueTotal += 1;
        if (!alloc) {
          const node = byId.get(id);
          if (node) dueMissing.push({ node, level: lvl });
        }
      }
    }
    const extraNodes = [];
    for (const id of allocatedSet) {
      if (totalPlan > 0 && !planLevelById.has(id)) {
        const node = byId.get(id);
        if (node) extraNodes.push(node);
      }
    }
    dueMissing.sort((a, b) => {
      const rank = (k) => (k === "keystone" ? 0 : k === "notable" ? 1 : k === "jewel" ? 2 : 3);
      return rank(a.node.kind) - rank(b.node.kind) || a.level - b.level;
    });

    const statAlloc = $("tr-stat-alloc");
    const statDue = $("tr-stat-due");
    const statPlan = $("tr-stat-plan");
    if (statAlloc) statAlloc.textContent = `${allocatedSet.size}`;
    if (statDue) statDue.textContent = `${allocInPlan}/${dueTotal}`;
    if (statPlan) statPlan.textContent = `${totalPlan}`;

    const clearBtn = $("tr-clear-manual");
    if (clearBtn) clearBtn.hidden = !(snap?.manualPassiveCount > 0);

    const searchBadge = $("tr-search-count");
    if (searchBadge) {
      searchBadge.hidden = !searchQuery.trim();
      searchBadge.textContent = `${searchMatches.size} match${searchMatches.size === 1 ? "" : "es"}`;
    }

    const dueList = $("tr-due-list");
    const nextDueSig = `${totalPlan}|${scrubLevel}|${dueMissing.slice(0, 40).map((d) => `${d.node.id}:${d.level}`).join(",")}`;
    if (dueList && nextDueSig !== dueSig) {
      dueSig = nextDueSig;
      if (!totalPlan) {
        dueList.replaceChildren(h("li", { class: "pw-empty" }, "Select or import a build to track passive progression."));
      } else if (!dueMissing.length) {
        dueList.replaceChildren(h("li", { class: "pw-empty" }, `Every planned node through Lv ${scrubLevel} is allocated.`));
      } else {
        dueList.replaceChildren(...dueMissing.slice(0, 40).map(({ node, level }) => h(
          "li",
          null,
          h("button", { class: "tr-node-btn", type: "button", onclick: () => focusNode(node.id) },
            h("span", { class: "tr-node-name" }, node.name || `Node #${node.id}`),
            h("span", { class: "sd-badge", dataset: { tone: node.kind === "keystone" ? "accent" : node.kind === "notable" ? "pending" : "neutral" } }, `Lv ${level}`)),
        )));
      }
    }

    const extraSection = $("tr-extra-box");
    const extraList = $("tr-extra-list");
    const nextExtraSig = extraNodes.slice(0, 30).map((n) => n.id).join(",");
    if (extraSection && extraList) {
      extraSection.hidden = extraNodes.length === 0;
      if (nextExtraSig !== extraSig) {
        extraSig = nextExtraSig;
        extraList.replaceChildren(...extraNodes.slice(0, 30).map((node) => h(
          "li",
          null,
          h("button", { class: "tr-node-btn", type: "button", onclick: () => focusNode(node.id) },
            h("span", { class: "tr-node-name" }, node.name || `Node #${node.id}`),
            h("span", { class: "sd-badge", dataset: { tone: "danger" } }, "Off-plan")),
        )));
      }
    }

    renderInspector();
  }

  async function ensureLoaded(force = false) {
    if (loading || (graph && !force)) return;
    loading = true;
    syncUi();
    const data = await call("get_passive_tree");
    loading = false;
    setGraph(data ?? null);
  }

  function mount() {
    if (mounted) return;
    mounted = true;
    const canvas = $("tr-canvas");
    if (!canvas) return;

    const tip = $("tr-hover");
    const clearHover = () => {
      if (hoveredId !== null) {
        hoveredId = null;
        canvas.style.cursor = "grab";
        if (tip) tip.hidden = true;
        draw();
      }
    };
    const clearDrag = () => {
      drag.active = false;
    };

    canvas.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      drag.active = true;
      drag.moved = false;
      drag.startX = event.clientX;
      drag.startY = event.clientY;
      drag.camX = cam.x;
      drag.camY = cam.y;
      canvas.setPointerCapture(event.pointerId);
    });

    canvas.addEventListener("pointermove", (event) => {
      if (drag.active) {
        const dx = event.clientX - drag.startX;
        const dy = event.clientY - drag.startY;
        if (Math.hypot(dx, dy) > 4) drag.moved = true;
        cam.x = drag.camX - dx / cam.zoom;
        cam.y = drag.camY - dy / cam.zoom;
        draw();
        return;
      }
      const hit = hitTest(event.clientX, event.clientY);
      const nextHover = hit?.id ?? null;
      if (nextHover !== hoveredId) {
        hoveredId = nextHover;
        canvas.style.cursor = hit ? "pointer" : "grab";
        if (tip) {
          if (hit) {
            const planLvl = planLevelById.get(hit.id);
            const sub = [hit.kind, planLvl != null ? `Lv ${planLvl}` : null, allocatedSet.has(hit.id) ? "Allocated" : null].filter(Boolean).join(" · ");
            tip.replaceChildren(
              h("b", null, hit.name || `Node #${hit.id}`),
              h("span", { class: "tr-tip-sub" }, sub),
              ...(hit.stats ?? []).slice(0, 2).map((line) => h("span", { class: "tr-tip-stat" }, line)),
            );
            tip.hidden = false;
          } else {
            tip.hidden = true;
          }
        }
        draw();
      }
    });

    canvas.addEventListener("pointerup", (event) => {
      if (!drag.active) return;
      drag.active = false;
      if (!drag.moved) {
        const hit = hitTest(event.clientX, event.clientY);
        selectedId = hit?.id ?? null;
        renderInspector();
        draw();
      }
    });
    canvas.addEventListener("pointercancel", clearDrag);
    canvas.addEventListener("lostpointercapture", clearDrag);
    canvas.addEventListener("pointerleave", clearHover);

    canvas.addEventListener("dblclick", (event) => {
      const hit = hitTest(event.clientX, event.clientY);
      if (hit) toggleNode(hit.id, !allocatedSet.has(hit.id));
    });

    canvas.addEventListener("wheel", (event) => {
      event.preventDefault();
      const { width, height } = canvasMetrics();
      const rect = canvas.getBoundingClientRect();
      const sx = event.clientX - rect.left;
      const sy = event.clientY - rect.top;
      const [wx, wy] = screenToWorld(sx, sy, width, height);
      const factor = event.deltaY < 0 ? 1.18 : 1 / 1.18;
      cam.zoom = clamp(cam.zoom * factor, 0.015, 1.2);
      cam.x = wx - (sx - width / 2) / cam.zoom;
      cam.y = wy - (sy - height / 2) / cam.zoom;
      draw();
    }, { passive: false });

    $("tr-lvl").addEventListener("input", (event) => {
      scrubLevel = clamp(Number.parseInt(event.target.value, 10) || 1, 1, 100);
      userScrubbed = true;
      syncUi();
      draw();
    });
    $("tr-lvl-down").addEventListener("click", () => {
      scrubLevel = clamp(scrubLevel - 1, 1, 100);
      userScrubbed = true;
      syncUi();
      draw();
    });
    $("tr-lvl-up").addEventListener("click", () => {
      scrubLevel = clamp(scrubLevel + 1, 1, 100);
      userScrubbed = true;
      syncUi();
      draw();
    });
    $("tr-lvl-mine").addEventListener("click", () => {
      scrubLevel = clamp(snap?.run?.level || 1, 1, 100);
      userScrubbed = false;
      syncUi();
      draw();
    });
    $("tr-search").addEventListener("input", (event) => {
      searchQuery = event.target.value;
      updateSearch();
      syncUi();
      draw();
    });
    $("tr-search").addEventListener("keydown", (event) => {
      if (event.key === "Enter" && searchMatches.size) {
        const first = [...searchMatches][0];
        focusNode(first);
      }
    });
    $("tr-fit-build").addEventListener("click", fitBuildOrAll);
    $("tr-fit-all").addEventListener("click", () => graph && fitNodes(graph.nodes));
    $("tr-build-only").addEventListener("change", (event) => {
      buildOnly = event.target.checked;
      draw();
    });
    $("tr-clear-manual").addEventListener("click", async () => {
      const next = await call("clear_manual_passives");
      if (next) {
        applySnapshot(next);
        toast("Cleared manual passive overrides", { tone: "success" });
      }
    });
    $("tr-reload").addEventListener("click", () => ensureLoaded(true));

    if (typeof ResizeObserver !== "undefined") {
      new ResizeObserver(() => {
        if (isVisible()) {
          if (graph && fitDoneForBuild !== (snap?.activeBuild?.id ?? "")) {
            if (fitBuildOrAll()) fitDoneForBuild = snap?.activeBuild?.id ?? "";
          } else {
            draw();
          }
        }
      }).observe(canvas);
    }
  }

  function update(nextSnap) {
    snap = nextSnap;
    if (!userScrubbed && finite(nextSnap?.run?.level)) {
      scrubLevel = clamp(nextSnap.run.level, 1, 100);
    }
    rebuildDerived();
    if (isVisible()) {
      syncUi();
      if (graph) {
        const buildId = snap?.activeBuild?.id ?? "";
        if (fitDoneForBuild !== buildId) {
          if (fitBuildOrAll()) fitDoneForBuild = buildId;
        } else {
          draw();
        }
      }
    }
  }

  function activate() {
    ensureLoaded(false);
    syncUi();
    requestAnimationFrame(() => {
      if (graph) {
        if (pendingFocusId != null && byId.has(pendingFocusId)) {
          const id = pendingFocusId;
          pendingFocusId = null;
          focusNode(id);
          return;
        }
        const buildId = snap?.activeBuild?.id ?? "";
        if (fitDoneForBuild !== buildId) {
          if (fitBuildOrAll()) fitDoneForBuild = buildId;
        } else {
          draw();
        }
      }
    });
  }

  function onTreeReady() {
    ensureLoaded(true);
  }

  function getNode(id) {
    return byId.get(id) ?? null;
  }

  function preload() {
    ensureLoaded(false);
  }

  return { mount, update, activate, onTreeReady, getNode, focusNode, preload };
}
