import { buildTreeModel } from "./tree-model.js";

const ART = new URL("./art/tree/", import.meta.url);

let pending = null;

async function fetchJson(name) {
  const response = await fetch(new URL(name, ART));
  if (!response.ok) throw new Error(`${name}: ${response.status}`);
  return response.json();
}

async function fetchModel() {
  const [data, atlas] = await Promise.all([fetchJson("data.json"), fetchJson("atlas.json")]);
  return buildTreeModel(data, atlas);
}

export function loadTreeModel() {
  if (!pending) {
    const attempt = fetchModel().catch(() => null);
    pending = attempt;
    attempt.then((model) => {
      if (!model && pending === attempt) pending = null;
    });
  }
  return pending;
}

export async function loadTreeSheet(sheet, scale = 1) {
  const response = await fetch(new URL(sheet.file, ART));
  if (!response.ok) return null;
  const blob = await response.blob();
  const options = { premultiplyAlpha: "premultiply", colorSpaceConversion: "none" };
  if (scale < 1) {
    options.resizeWidth = Math.max(1, Math.round(sheet.w * scale));
    options.resizeHeight = Math.max(1, Math.round(sheet.h * scale));
    options.resizeQuality = "high";
  }
  return createImageBitmap(blob, options);
}

const TILE_SHEET_IDLE_MS = 30_000;
const tileSheets = new Map();
let tileRelease = 0;

function releaseTileSheets() {
  for (const loaded of tileSheets.values()) loaded.then((image) => image?.close());
  tileSheets.clear();
}

function tileScale(frame, size) {
  let scale = 1;
  while (scale / 2 >= (size * 2) / Math.max(frame.w, frame.h)) scale /= 2;
  return scale;
}

function tileSheet(sheet, scale) {
  clearTimeout(tileRelease);
  tileRelease = setTimeout(releaseTileSheets, TILE_SHEET_IDLE_MS);
  const key = `${sheet.file}@${scale}`;
  if (!tileSheets.has(key)) {
    const loaded = loadTreeSheet(sheet, scale).catch(() => null);
    tileSheets.set(key, loaded);
    loaded.then((image) => {
      if (!image) tileSheets.delete(key);
    });
  }
  return tileSheets.get(key);
}

export async function treeSpriteUrl(model, frame, size) {
  const sheet = frame && model.sheets.get(frame.sheet);
  if (!sheet) return null;
  const image = await tileSheet(sheet, tileScale(frame, size));
  if (!image) return null;
  const k = image.width / sheet.w;
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const context = canvas.getContext("2d");
  if (!context) return null;
  context.imageSmoothingQuality = "high";
  context.drawImage(image, frame.x * k, frame.y * k, frame.w * k, frame.h * k, 0, 0, size, size);
  return canvas.toDataURL("image/png");
}
