use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use wayofexile_core::store;

use super::safe_name;

pub const SKILLS_SHEET: &str = "skills";
pub const TREE_DATA_FILE: &str = "tree-data.json";
pub const TREE_SHEETS: [&str; 8] = [
    "skills",
    "skills-disabled",
    "frame",
    "line",
    "group-background",
    "mastery-effect-active",
    "mastery-effect-disabled",
    "background",
];
const REQUIRED_SHEETS: [&str; 4] = ["skills", "skills-disabled", "frame", "line"];
const NODE_PREFIXES: [&str; 3] = ["notableActive", "keystoneActive", "normalActive"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AscendancySpriteRef {
    pub sheet_base: String,
    pub frame_key: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TreeIndex {
    pub by_graph_id: BTreeMap<u32, String>,
    pub by_name: BTreeMap<String, String>,
    pub ascendancies: BTreeMap<String, AscendancySpriteRef>,
}

impl TreeIndex {
    pub fn class_sheets(&self) -> BTreeSet<String> {
        self.ascendancies
            .values()
            .map(|found| found.sheet_base.clone())
            .filter(|stem| safe_name(stem))
            .collect()
    }
}

#[derive(Deserialize)]
struct RawNode {
    skill: Option<u32>,
    name: Option<String>,
    icon: Option<String>,
    #[serde(default, rename = "isNotable")]
    notable: bool,
    #[serde(default, rename = "isKeystone")]
    keystone: bool,
}

#[derive(Deserialize)]
struct RawAscendancy {
    name: Option<String>,
}

#[derive(Deserialize)]
struct RawClass {
    name: String,
    #[serde(default)]
    ascendancies: Vec<Option<RawAscendancy>>,
}

#[derive(Deserialize)]
struct RawTree {
    nodes: BTreeMap<String, RawNode>,
    #[serde(default)]
    classes: Vec<RawClass>,
}

pub fn build_index(bytes: &[u8]) -> Option<TreeIndex> {
    let raw: RawTree = serde_json::from_slice(bytes).ok()?;
    if raw.nodes.is_empty() {
        return None;
    }
    let mut nodes: Vec<(u32, &str, &RawNode)> = raw
        .nodes
        .values()
        .filter_map(|node| Some((node.skill?, node.icon.as_deref()?, node)))
        .collect();
    nodes.sort_by_key(|(skill, _, _)| *skill);
    let mut index = TreeIndex::default();
    for (skill, icon, _) in &nodes {
        index.by_graph_id.insert(*skill, (*icon).to_owned());
    }
    for strong in [true, false] {
        for (_, icon, node) in &nodes {
            if (node.notable || node.keystone) != strong {
                continue;
            }
            if let Some(name) = &node.name {
                index
                    .by_name
                    .entry(name.to_lowercase())
                    .or_insert_with(|| (*icon).to_owned());
            }
        }
    }
    for class in raw.classes.iter().filter(|class| safe_name(&class.name)) {
        for (position, ascendancy) in class.ascendancies.iter().enumerate() {
            let Some(name) = ascendancy.as_ref().and_then(|entry| entry.name.as_deref()) else {
                continue;
            };
            index
                .ascendancies
                .entry(name.to_lowercase())
                .or_insert_with(|| AscendancySpriteRef {
                    sheet_base: format!("background-{}", class.name.to_ascii_lowercase()),
                    frame_key: format!("class{}:Class{}", class.name, position + 1),
                });
        }
    }
    Some(index)
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Deserialize)]
struct FrameEntry {
    frame: Rect,
}

#[derive(Deserialize)]
struct FrameFile {
    frames: BTreeMap<String, FrameEntry>,
}

type Frames = Arc<BTreeMap<String, Rect>>;

#[derive(Debug, Clone)]
pub struct Sprite {
    pub sheet: String,
    pub rect: Rect,
}

struct Cache {
    generation: u64,
    index: Option<Arc<TreeIndex>>,
    sheets: BTreeMap<String, Frames>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    generation: 0,
    index: None,
    sheets: BTreeMap::new(),
});

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn invalidate_tree() {
    let mut cache = cache();
    cache.generation = cache.generation.wrapping_add(1);
    cache.index = None;
    cache.sheets.clear();
}

pub fn ggg_dir(art_dir: &Path) -> PathBuf {
    art_dir.join("ggg")
}

pub fn load_index(art_dir: &Path) -> Option<Arc<TreeIndex>> {
    let seen = {
        let guard = cache();
        if let Some(cached) = &guard.index {
            return Some(Arc::clone(cached));
        }
        guard.generation
    };
    let path = ggg_dir(art_dir).join("tree-index.json");
    if !path.is_file() {
        return None;
    }
    let index: TreeIndex = store::read_json_or_default(&path).ok()?;
    let index = Arc::new(index);
    let mut guard = cache();
    if guard.generation == seen {
        guard.index = Some(Arc::clone(&index));
    }
    Some(index)
}

pub fn tree_sheet_stems(art_dir: &Path) -> Vec<String> {
    let mut stems: Vec<String> = TREE_SHEETS.iter().map(|stem| (*stem).to_owned()).collect();
    if let Some(index) = load_index(art_dir) {
        stems.extend(index.class_sheets());
    }
    stems
}

pub fn tree_ready(art_dir: &Path) -> bool {
    let dir = ggg_dir(art_dir);
    dir.join(TREE_DATA_FILE).is_file()
        && REQUIRED_SHEETS.iter().all(|stem| {
            dir.join(format!("{stem}.webp")).is_file() && dir.join(format!("{stem}.json")).is_file()
        })
}

pub fn tree_complete(art_dir: &Path) -> bool {
    let dir = ggg_dir(art_dir);
    tree_ready(art_dir)
        && tree_sheet_stems(art_dir).iter().all(|stem| {
            dir.join(format!("{stem}.webp")).is_file() && dir.join(format!("{stem}.json")).is_file()
        })
}

pub fn tree_payload(art_dir: &Path) -> Option<Vec<u8>> {
    let dir = ggg_dir(art_dir);
    if !tree_ready(art_dir) {
        return None;
    }
    let data = std::fs::read(dir.join(TREE_DATA_FILE)).ok()?;
    let mut payload = Vec::with_capacity(data.len() + 512 * 1024);
    payload.extend_from_slice(b"{\"data\":");
    payload.extend_from_slice(&data);
    payload.extend_from_slice(b",\"sheets\":{");
    let mut first = true;
    for stem in tree_sheet_stems(art_dir) {
        if !dir.join(format!("{stem}.webp")).is_file() {
            continue;
        }
        let Ok(frames) = std::fs::read(dir.join(format!("{stem}.json"))) else {
            continue;
        };
        if !first {
            payload.push(b',');
        }
        first = false;
        payload.extend_from_slice(serde_json::to_string(&stem).ok()?.as_bytes());
        payload.push(b':');
        payload.extend_from_slice(&frames);
    }
    payload.extend_from_slice(b"}}");
    Some(payload)
}

pub fn tree_sheet_image(art_dir: &Path, stem: &str) -> Option<Vec<u8>> {
    if !safe_name(stem) || !tree_sheet_stems(art_dir).iter().any(|known| known == stem) {
        return None;
    }
    std::fs::read(ggg_dir(art_dir).join(format!("{stem}.webp"))).ok()
}

fn load_frames(art_dir: &Path, sheet_base: &str) -> Option<Frames> {
    if !safe_name(sheet_base) {
        return None;
    }
    let seen = {
        let guard = cache();
        if let Some(cached) = guard.sheets.get(sheet_base) {
            return Some(Arc::clone(cached));
        }
        guard.generation
    };
    let dir = ggg_dir(art_dir);
    if !dir.join(format!("{sheet_base}.webp")).is_file() {
        return None;
    }
    let bytes = std::fs::read(dir.join(format!("{sheet_base}.json"))).ok()?;
    let file: FrameFile = serde_json::from_slice(&bytes).ok()?;
    let frames: Frames = Arc::new(
        file.frames
            .into_iter()
            .map(|(key, entry)| (key, entry.frame))
            .collect(),
    );
    let mut guard = cache();
    if guard.generation == seen {
        guard
            .sheets
            .insert(sheet_base.to_owned(), Arc::clone(&frames));
    }
    Some(frames)
}

pub fn resolve_passive(
    art_dir: &Path,
    graph_id: Option<u32>,
    title: Option<&str>,
) -> Option<Sprite> {
    let index = load_index(art_dir)?;
    let icon = graph_id
        .and_then(|id| index.by_graph_id.get(&id))
        .or_else(|| title.and_then(|name| index.by_name.get(&name.to_lowercase())))?;
    let frames = load_frames(art_dir, SKILLS_SHEET)?;
    NODE_PREFIXES.iter().find_map(|prefix| {
        frames.get(&format!("{prefix}:{icon}")).map(|rect| Sprite {
            sheet: format!("{SKILLS_SHEET}.webp"),
            rect: *rect,
        })
    })
}

pub fn ascendancy_sheet(art_dir: &Path, ascendancy: &str) -> Option<AscendancySpriteRef> {
    load_index(art_dir)?
        .ascendancies
        .get(&ascendancy.to_lowercase())
        .cloned()
}

pub fn resolve_ascendancy(art_dir: &Path, ascendancy: &str) -> Option<Sprite> {
    let found = ascendancy_sheet(art_dir, ascendancy)?;
    let frames = load_frames(art_dir, &found.sheet_base)?;
    let rect = *frames.get(&found.frame_key)?;
    Some(Sprite {
        sheet: format!("{}.webp", found.sheet_base),
        rect,
    })
}
