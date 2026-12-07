use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const TIER_SUFFIXES: [&str; 3] = [" I", " II", " III"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_type: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    pub unique: bool,
}

pub type Catalog = BTreeMap<String, CatalogEntry>;

#[derive(Deserialize)]
struct Flags {
    #[serde(default)]
    unique: bool,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(rename = "type")]
    item_type: Option<String>,
    name: Option<String>,
    flags: Option<Flags>,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    id: String,
    #[serde(default)]
    entries: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawItems {
    result: Vec<RawGroup>,
}

pub fn build_catalog(bytes: &[u8]) -> Option<Vec<u8>> {
    let raw: RawItems = serde_json::from_slice(bytes).ok()?;
    let mut catalog = Catalog::new();
    let mut tiered: Vec<(usize, String, String, String)> = Vec::new();
    for group in &raw.result {
        for entry in &group.entries {
            let unique = entry.flags.as_ref().is_some_and(|flags| flags.unique);
            match (unique, &entry.name, &entry.item_type) {
                (true, Some(name), item_type) => {
                    catalog
                        .entry(name.to_lowercase())
                        .or_insert_with(|| CatalogEntry {
                            name: Some(name.clone()),
                            item_type: item_type.clone(),
                            group: group.id.clone(),
                            unique: true,
                        });
                }
                (false, _, Some(item_type)) => {
                    catalog
                        .entry(item_type.to_lowercase())
                        .or_insert_with(|| CatalogEntry {
                            name: None,
                            item_type: Some(item_type.clone()),
                            group: group.id.clone(),
                            unique: false,
                        });
                    let tier = TIER_SUFFIXES
                        .iter()
                        .position(|suffix| item_type.ends_with(suffix));
                    if let Some(tier) = tier {
                        let stem = &item_type[..item_type.len() - TIER_SUFFIXES[tier].len()];
                        tiered.push((
                            tier,
                            stem.to_lowercase(),
                            item_type.clone(),
                            group.id.clone(),
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    tiered.sort_by_key(|(tier, _, _, _)| *tier);
    for (_, stem, item_type, group) in tiered {
        catalog.entry(stem).or_insert(CatalogEntry {
            name: None,
            item_type: Some(item_type),
            group,
            unique: false,
        });
    }
    serde_json::to_vec_pretty(&catalog).ok()
}

#[derive(Deserialize)]
struct StaticEntry {
    text: Option<String>,
    image: Option<String>,
}

#[derive(Deserialize)]
struct StaticGroup {
    #[serde(default)]
    entries: Vec<StaticEntry>,
}

#[derive(Deserialize)]
struct StaticFile {
    result: Vec<StaticGroup>,
}

pub fn build_static(bytes: &[u8]) -> Option<Vec<u8>> {
    let raw: StaticFile = serde_json::from_slice(bytes).ok()?;
    let mut images: BTreeMap<String, String> = BTreeMap::new();
    for entry in raw.result.iter().flat_map(|group| &group.entries) {
        if let (Some(text), Some(image)) = (&entry.text, &entry.image) {
            images
                .entry(text.to_lowercase())
                .or_insert_with(|| image.clone());
        }
    }
    serde_json::to_vec_pretty(&images).ok()
}

pub fn search_body(entry: &CatalogEntry) -> Value {
    let mut query = json!({ "status": { "option": "any" } });
    if let Some(name) = entry.name.as_ref().filter(|_| entry.unique) {
        query["name"] = json!(name);
    }
    if let Some(item_type) = &entry.item_type {
        query["type"] = json!(item_type);
    }
    if !entry.unique && !matches!(entry.group.as_str(), "gem" | "currency") {
        query["filters"] = json!({
            "type_filters": {
                "filters": {
                    "rarity": { "option": "nonunique" }
                }
            }
        });
    }
    json!({ "query": query, "sort": { "price": "asc" } })
}

#[derive(Deserialize)]
struct SearchReply {
    id: String,
    #[serde(default)]
    result: Vec<String>,
}

pub fn parse_search(bytes: &[u8]) -> Option<(String, String)> {
    let reply: SearchReply = serde_json::from_slice(bytes).ok()?;
    let first = reply.result.into_iter().next()?;
    Some((reply.id, first))
}

#[derive(Deserialize)]
struct FetchedItem {
    icon: Option<String>,
}

#[derive(Deserialize)]
struct FetchedListing {
    item: Option<FetchedItem>,
}

#[derive(Deserialize)]
struct FetchReply {
    #[serde(default)]
    result: Vec<Option<FetchedListing>>,
}

pub fn parse_fetch_icon(bytes: &[u8]) -> Option<String> {
    let reply: FetchReply = serde_json::from_slice(bytes).ok()?;
    reply
        .result
        .into_iter()
        .flatten()
        .find_map(|listing| listing.item?.icon)
}

pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
