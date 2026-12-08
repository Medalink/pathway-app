use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use wayofexile_core::store;

use super::safe_name;

pub const SKILLS_SHEET: &str = "skills";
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeGraphNode {
    pub id: u32,
    pub name: String,
    pub kind: String,
    pub x: f32,
    pub y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ascendancy: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stats: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub out: Vec<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TreeGraph {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub nodes: Vec<TreeGraphNode>,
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
    #[serde(default, rename = "isJewelSocket")]
    jewel_socket: bool,
    #[serde(rename = "ascendancyId")]
    ascendancy_id: Option<String>,
    #[serde(rename = "classStartIndex")]
    class_start_index: Option<Vec<u32>>,
    #[serde(default)]
    stats: Vec<String>,
    x: Option<f64>,
    y: Option<f64>,
    #[serde(default)]
    out: Vec<String>,
}

#[derive(Deserialize)]
struct RawAscendancy {
    id: Option<String>,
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
    min_x: Option<f64>,
    min_y: Option<f64>,
    max_x: Option<f64>,
    max_y: Option<f64>,
}

pub fn build_index_and_graph(bytes: &[u8]) -> Option<(TreeIndex, TreeGraph)> {
    let raw: RawTree = serde_json::from_slice(bytes).ok()?;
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
    let mut asc_names: BTreeMap<String, String> = BTreeMap::new();
    for class in raw.classes.iter().filter(|class| safe_name(&class.name)) {
        for (position, ascendancy) in class.ascendancies.iter().enumerate() {
            let Some(entry) = ascendancy.as_ref() else {
                continue;
            };
            let Some(name) = entry.name.as_deref() else {
                continue;
            };
            if let Some(id) = entry.id.as_deref() {
                asc_names.insert(id.to_owned(), name.to_owned());
            }
            index
                .ascendancies
                .entry(name.to_lowercase())
                .or_insert_with(|| AscendancySpriteRef {
                    sheet_base: format!("background-{}", class.name.to_ascii_lowercase()),
                    frame_key: format!("class{}:Class{}", class.name, position + 1),
                });
        }
    }

    let valid_ids: HashSet<u32> = raw
        .nodes
        .values()
        .filter_map(|node| {
            let id = node.skill?;
            let _ = (node.x?, node.y?);
            Some(id)
        })
        .collect();

    let mut graph_nodes = Vec::with_capacity(valid_ids.len());
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut seen_ids = HashSet::with_capacity(valid_ids.len());

    for node in raw.nodes.values() {
        let (Some(id), Some(raw_x), Some(raw_y)) = (node.skill, node.x, node.y) else {
            continue;
        };
        if !seen_ids.insert(id) {
            continue;
        }
        let x = raw_x as f32;
        let y = raw_y as f32;
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
        let is_start = node
            .class_start_index
            .as_ref()
            .is_some_and(|list| !list.is_empty());
        let kind = if is_start {
            "start"
        } else if node.keystone {
            "keystone"
        } else if node.notable {
            "notable"
        } else if node.jewel_socket {
            "jewel"
        } else {
            "small"
        };
        let ascendancy = node
            .ascendancy_id
            .as_deref()
            .filter(|val| !val.is_empty())
            .map(|id_str| {
                asc_names
                    .get(id_str)
                    .cloned()
                    .unwrap_or_else(|| id_str.to_owned())
            });
        let out: Vec<u32> = node
            .out
            .iter()
            .filter_map(|target| target.parse::<u32>().ok())
            .filter(|target| *target != id && valid_ids.contains(target))
            .collect();
        graph_nodes.push(TreeGraphNode {
            id,
            name: node.name.clone().unwrap_or_default(),
            kind: kind.to_owned(),
            x,
            y,
            ascendancy,
            stats: node.stats.clone(),
            out,
        });
    }
    graph_nodes.sort_by_key(|node| node.id);

    let graph = TreeGraph {
        min_x: raw
            .min_x
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| if min_x.is_finite() { min_x } else { -1000.0 }),
        min_y: raw
            .min_y
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| if min_y.is_finite() { min_y } else { -1000.0 }),
        max_x: raw
            .max_x
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| if max_x.is_finite() { max_x } else { 1000.0 }),
        max_y: raw
            .max_y
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or_else(|| if max_y.is_finite() { max_y } else { 1000.0 }),
        nodes: graph_nodes,
    };

    Some((index, graph))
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
    graph: Option<Arc<TreeGraph>>,
    sheets: BTreeMap<String, Frames>,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    generation: 0,
    index: None,
    graph: None,
    sheets: BTreeMap::new(),
});

fn cache() -> std::sync::MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn invalidate_tree() {
    let mut cache = cache();
    cache.generation = cache.generation.wrapping_add(1);
    cache.index = None;
    cache.graph = None;
    cache.sheets.clear();
}

pub fn ggg_dir(art_dir: &Path) -> std::path::PathBuf {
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

pub fn load_graph(art_dir: &Path) -> Option<Arc<TreeGraph>> {
    let seen = {
        let guard = cache();
        if let Some(cached) = &guard.graph {
            return Some(Arc::clone(cached));
        }
        guard.generation
    };
    let path = ggg_dir(art_dir).join("tree-graph.json");
    if !path.is_file() {
        return None;
    }
    let graph: TreeGraph = store::read_json_or_default(&path).ok()?;
    if graph.nodes.is_empty() {
        return None;
    }
    let graph = Arc::new(graph);
    let mut guard = cache();
    if guard.generation == seen {
        guard.graph = Some(Arc::clone(&graph));
    }
    Some(graph)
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
