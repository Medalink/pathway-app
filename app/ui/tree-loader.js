import { tauriInvoke } from "./shared.js";
import { buildTreeModel } from "./tree-model.js";

let pending = null;

async function fetchModel() {
  const buffer = await tauriInvoke("get_passive_tree");
  const payload = JSON.parse(new TextDecoder().decode(buffer));
  if (!payload?.data) return null;
  return buildTreeModel(payload.data, payload.sheets);
}

export function forgetTreeModel() {
  pending = null;
}

export function loadTreeModel(force = false) {
  if (force) pending = null;
  if (!pending) {
    const attempt = fetchModel().catch(() => null);
    pending = attempt;
    attempt.then((model) => {
      if (!model && pending === attempt) pending = null;
    });
  }
  return pending;
}

export async function loadTreeSheet(sheet) {
  const buffer = await tauriInvoke("read_tree_sheet", { sheet }).catch(() => null);
  if (!buffer?.byteLength) return null;
  return createImageBitmap(new Blob([buffer], { type: "image/webp" }), { premultiplyAlpha: "premultiply", colorSpaceConversion: "none" });
}
