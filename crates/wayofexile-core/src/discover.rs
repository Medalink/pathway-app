use std::fs;
use std::path::{Path, PathBuf};

use crate::model::DiscoveredPaths;

const GAME_FOLDER: &str = "Path of Exile 2";
const STEAM_APP_ID: &str = "2694490";
const DOCS_GAME_FOLDER: [&str; 2] = ["My Games", "Path of Exile 2"];
const POB_FOLDER: [&str; 2] = ["Path of Building (PoE2)", "Builds"];
const CONFIG_INI: &str = "poe2_production_Config.ini";

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn quoted_pair(line: &str) -> Option<(String, String)> {
    let mut parts = line.split('"');
    parts.next()?;
    let key = parts.next()?;
    parts.next()?;
    let value = parts.next()?;
    Some((key.to_owned(), value.replace("\\\\", "\\")))
}

fn library_paths_from_vdf(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(quoted_pair)
        .filter(|(key, _)| key == "path")
        .map(|(_, value)| PathBuf::from(value))
        .collect()
}

fn install_dir_from_manifest(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .filter_map(quoted_pair)
        .find(|(key, _)| key == "installdir")
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty())
}

fn drive_roots() -> Vec<PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    ('C'..='Z')
        .map(|letter| PathBuf::from(format!("{letter}:\\")))
        .filter(|root| root.is_dir())
        .collect()
}

fn steam_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = env_path(variable) {
            roots.push(base.join("Steam"));
        }
    }
    if let Some(home) = home {
        roots.push(home.join(".steam").join("steam"));
        roots.push(home.join(".local").join("share").join("Steam"));
        roots.push(
            home.join(".var")
                .join("app")
                .join("com.valvesoftware.Steam")
                .join(".local")
                .join("share")
                .join("Steam"),
        );
        roots.push(
            home.join("Library")
                .join("Application Support")
                .join("Steam"),
        );
    }
    for drive in drive_roots() {
        roots.push(drive.join("Steam"));
        roots.push(drive.join("SteamLibrary"));
        roots.push(drive.join("Games").join("Steam"));
        roots.push(drive.join("Program Files (x86)").join("Steam"));
    }
    roots
}

fn game_dir_in_library(library: &Path) -> Option<PathBuf> {
    let steamapps = library.join("steamapps");
    let manifest = steamapps.join(format!("appmanifest_{STEAM_APP_ID}.acf"));
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Some(install_dir) = install_dir_from_manifest(&text)
    {
        let candidate = steamapps.join("common").join(install_dir);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    let default = steamapps.join("common").join(GAME_FOLDER);
    default.is_dir().then_some(default)
}

fn find_game_dir(home: Option<&Path>) -> Option<PathBuf> {
    let mut libraries = Vec::new();
    for root in steam_roots(home) {
        if let Ok(vdf) = fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
            libraries.extend(library_paths_from_vdf(&vdf));
        }
        libraries.push(root);
    }
    if let Some(found) = libraries
        .iter()
        .find_map(|library| game_dir_in_library(library))
    {
        return Some(found);
    }
    let mut standalone = Vec::new();
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(base) = env_path(variable) {
            standalone.push(base.join("Grinding Gear Games").join(GAME_FOLDER));
        }
    }
    for drive in drive_roots() {
        standalone.push(drive.join("Games").join(GAME_FOLDER));
        standalone.push(
            drive
                .join("Program Files (x86)")
                .join("Grinding Gear Games")
                .join(GAME_FOLDER),
        );
    }
    standalone.into_iter().find(|candidate| candidate.is_dir())
}

fn documents_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for variable in ["OneDrive", "OneDriveConsumer"] {
        if let Some(base) = env_path(variable) {
            roots.push(base.join("Documents"));
        }
    }
    if let Some(home) = home {
        roots.push(home.join("Documents"));
        roots.push(home.join("OneDrive").join("Documents"));
    }
    roots
}

fn join_all(base: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

pub fn discover_paths() -> DiscoveredPaths {
    let home = env_path("USERPROFILE").or_else(|| env_path("HOME"));
    let documents = documents_roots(home.as_deref());
    let game_dir = find_game_dir(home.as_deref());
    let docs_dir = documents
        .iter()
        .map(|root| join_all(root, &DOCS_GAME_FOLDER))
        .find(|candidate| candidate.is_dir());
    let pob_dir = documents
        .iter()
        .map(|root| join_all(root, &POB_FOLDER))
        .find(|candidate| candidate.is_dir());
    let client_log = game_dir
        .as_ref()
        .map(|dir| dir.join("logs").join("Client.txt"))
        .filter(|path| path.is_file());
    let config_ini = docs_dir
        .as_ref()
        .map(|dir| dir.join(CONFIG_INI))
        .filter(|path| path.is_file());
    DiscoveredPaths {
        game_dir,
        client_log,
        docs_dir,
        config_ini,
        pob_dir,
    }
}
