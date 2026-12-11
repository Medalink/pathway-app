const ASCENDANCY_LEVELS = [20, 20, 30, 30, 45, 45, 60, 60];
const PLANNED_COST = 1;
const OFF_PLAN_COST = 4;

function clamp(value, lo, hi) {
  return Math.max(lo, Math.min(hi, value));
}

export function planLevels(build, isAscendancy) {
  const levels = new Map();
  const ids = build?.passiveGraphIds ?? [];
  const cap = clamp(Number(build?.passivePlanCap) || 80, 2, 100);
  const total = ids.length;
  let ascSlot = 0;
  ids.forEach((id, i) => {
    let level;
    if (isAscendancy(id)) {
      level = ASCENDANCY_LEVELS[ascSlot] ?? cap;
      ascSlot += 1;
    } else if (total <= 1) {
      level = 1;
    } else {
      level = clamp(1 + Math.floor((i * (cap - 1)) / (total - 1)), 1, 100);
    }
    levels.set(id, level);
  });
  for (const step of build?.steps ?? []) {
    if (step.kind === "passive" && Number.isFinite(step.passiveGraphId)) levels.set(step.passiveGraphId, clamp(step.level, 1, 100));
  }
  return levels;
}

function walkable(node) {
  return !node.hidden && !node.ascendancy;
}

function cheapestPaths(model, seeds, planned) {
  const count = model.nodes.length;
  const dist = new Float64Array(count).fill(Infinity);
  const parent = new Int32Array(count).fill(-1);
  const heap = [];
  const push = (index, cost) => {
    heap.push([cost, index]);
    let i = heap.length - 1;
    while (i > 0) {
      const up = (i - 1) >> 1;
      if (heap[up][0] <= heap[i][0]) break;
      [heap[up], heap[i]] = [heap[i], heap[up]];
      i = up;
    }
  };
  const pop = () => {
    const top = heap[0];
    const last = heap.pop();
    if (heap.length) {
      heap[0] = last;
      let i = 0;
      for (;;) {
        const l = i * 2 + 1;
        const r = l + 1;
        let m = i;
        if (l < heap.length && heap[l][0] < heap[m][0]) m = l;
        if (r < heap.length && heap[r][0] < heap[m][0]) m = r;
        if (m === i) break;
        [heap[m], heap[i]] = [heap[i], heap[m]];
        i = m;
      }
    }
    return top;
  };
  for (const seed of seeds) {
    dist[seed] = 0;
    push(seed, 0);
  }
  while (heap.length) {
    const [cost, index] = pop();
    if (cost > dist[index]) continue;
    for (const next of model.nodes[index].neighbors) {
      const node = model.nodes[next];
      if (!walkable(node) || node.kind === "classStart") continue;
      const step = planned.has(next) ? PLANNED_COST : OFF_PLAN_COST;
      const total = cost + step;
      if (total < dist[next]) {
        dist[next] = total;
        parent[next] = index;
        push(next, total);
      }
    }
  }
  return { dist, parent };
}

function trailWithin(model, allocated, from, to) {
  if (from === to) return [from];
  const parent = new Map([[from, -1]]);
  const queue = [from];
  while (queue.length) {
    const index = queue.shift();
    for (const next of model.nodes[index].neighbors) {
      if (parent.has(next) || !allocated.has(next)) continue;
      parent.set(next, index);
      if (next === to) {
        const trail = [to];
        let at = index;
        while (at !== -1) {
          trail.push(at);
          at = parent.get(at);
        }
        return trail.reverse();
      }
      queue.push(next);
    }
  }
  return null;
}

export function nextPassiveRoute(model, { allocatedSkills, plannedSkills, levels, classIndex, lastKey, upcoming = 3 }) {
  const allocated = new Set();
  for (const skill of allocatedSkills ?? []) {
    const index = model.bySkill.get(skill);
    if (index !== undefined && walkable(model.nodes[index])) allocated.add(index);
  }
  const start = classIndex == null ? undefined : model.startByClass.get(classIndex);
  if (start !== undefined) allocated.add(start);
  if (!allocated.size) return null;

  const planned = new Set();
  const order = [];
  (plannedSkills ?? []).forEach((skill, position) => {
    const index = model.bySkill.get(skill);
    if (index === undefined || !walkable(model.nodes[index])) return;
    planned.add(index);
    if (!allocated.has(index)) order.push({ index, level: levels?.get(skill) ?? 100, position });
  });
  if (!order.length) return null;

  const { dist, parent } = cheapestPaths(model, allocated, planned);
  const reachable = order.filter((entry) => Number.isFinite(dist[entry.index]));
  if (!reachable.length) return null;
  reachable.sort((a, b) => a.level - b.level || dist[a.index] - dist[b.index] || a.position - b.position);
  const target = reachable[0].index;

  const toTarget = [];
  let at = target;
  while (at !== -1 && !allocated.has(at)) {
    toTarget.push(at);
    at = parent[at];
  }
  const attach = at;
  toTarget.reverse();

  const lastIndex = lastKey ? model.byKey.get(lastKey) : undefined;
  const last = lastIndex !== undefined && allocated.has(lastIndex) ? lastIndex : attach;
  const trail = trailWithin(model, allocated, last, attach) ?? [attach];
  const route = [...trail, ...toTarget];

  return {
    last,
    attach,
    next: toTarget[0],
    target,
    route,
    travel: toTarget.length,
    allocated,
    later: reachable.slice(1, 1 + upcoming).map((entry) => entry.index),
  };
}

export function passiveChain(model, route, classIndex, taken = 3) {
  const start = classIndex == null ? undefined : model.startByClass.get(classIndex);
  const fromStart = start === undefined ? null : trailWithin(model, route.allocated, start, route.attach);
  return [...(fromStart ?? [route.attach]).slice(-taken), route.next];
}
