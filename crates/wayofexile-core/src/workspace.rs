use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::builds::{self, BuildCatalog};
use crate::discover;
use crate::error::{Error, Result};
use crate::game_data::GameData;
use crate::grader;
use crate::import::{self, ImportSource, ImportedMaxrollBuild};
use crate::model::{
    ActiveBuild, AppSnapshot, BuildFormat, BuildSummary, DiscoveredPaths, HealthInfo, ItemGrade,
    LogEvent, LogEventKind, LootFilterRef, OverlayConfig, ProgressState, RunState, Settings,
    SettingsPatch, UnmatchedLine, UpdaterStatus, VendorRegex, VettingEntry, VettingReport,
    WidgetPlacement,
};
use crate::reducer;
use crate::store::{self, Paths};
use crate::tail::{self, IngestReport, TailState};

const MAX_ART_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ART_KEY_CHARS: usize = 128;
const MAX_LEVEL: u8 = 100;
const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Default)]
struct JournalCache {
    len: u64,
    modified: Option<SystemTime>,
    events: Vec<LogEvent>,
}

pub struct Workspace {
    paths: Paths,
    game: &'static GameData,
    catalog: Mutex<BuildCatalog>,
    journal: Mutex<JournalCache>,
    write_lock: Mutex<()>,
}

pub fn client_log_path(settings: &Settings) -> Option<PathBuf> {
    settings
        .game_dir
        .as_deref()
        .map(|dir| Path::new(dir).join("logs").join("Client.txt"))
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = chunk.get(1).copied().map_or(0, u32::from);
        let third = chunk.get(2).copied().map_or(0, u32::from);
        let value = (first << 16) | (second << 8) | third;
        let sextet = |shift: u32| char::from(BASE64_TABLE[((value >> shift) & 0x3F) as usize]);
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if chunk.len() > 1 { sextet(6) } else { '=' });
        out.push(if chunk.len() > 2 { sextet(0) } else { '=' });
    }
    out
}

fn art_mime(key: &str) -> Option<&'static str> {
    let extension = Path::new(key).extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        _ => None,
    }
}

fn valid_art_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= MAX_ART_KEY_CHARS
        && !key.contains("..")
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn safe_display_stem(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for ch in raw.chars() {
        if out.len() >= 80 {
            break;
        }
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    let trimmed = out.trim_matches(|ch: char| ch.is_whitespace() || ch == '.');
    if trimmed.is_empty() || is_windows_reserved_stem(trimmed) {
        fallback.to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn count_image_files(dir: &Path) -> u32 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| !kind.is_dir())
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| art_mime(name).is_some())
        })
        .count() as u32
}

fn list_local_filters(docs_dir: Option<&Path>) -> Vec<String> {
    let Some(dir) = docs_dir else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            name.to_ascii_lowercase()
                .ends_with(".filter")
                .then_some(name)
        })
        .collect();
    names.sort();
    names
}

fn count_art_files(dir: &Path) -> u32 {
    count_image_files(dir).saturating_add(count_image_files(&dir.join("items")))
}

impl Workspace {
    pub fn open(data_dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = data_dir.into();
        Self::open_with(Paths::new(dir.clone(), dir))
    }

    pub fn open_default() -> Result<Self> {
        Self::open_with(store::default_locations())
    }

    pub fn open_with(paths: Paths) -> Result<Self> {
        for dir in [paths.settings_dir(), paths.data_dir()] {
            fs::create_dir_all(dir)
                .map_err(|err| Error::io(format!("creating {}", dir.display()), err))?;
        }
        Ok(Self {
            paths,
            game: GameData::get(),
            catalog: Mutex::new(BuildCatalog::default()),
            journal: Mutex::new(JournalCache::default()),
            write_lock: Mutex::new(()),
        })
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn game(&self) -> &'static GameData {
        self.game
    }

    pub fn discover_paths(&self) -> DiscoveredPaths {
        discover::discover_paths()
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn load_settings(&self) -> Result<Settings> {
        let mut settings: Settings = store::read_json_or_default(&self.paths.settings())?;
        settings.data_dir = self.paths.data_dir().to_string_lossy().into_owned();
        Ok(settings)
    }

    pub fn update_settings(&self, patch: SettingsPatch) -> Result<Settings> {
        let _guard = self.guard();
        let mut settings = self.load_settings()?;
        settings.apply(patch);
        store::write_json(&self.paths.settings(), &settings)?;
        Ok(settings)
    }

    pub fn disable_upload_groups(&self, refused: &[String]) -> Result<Vec<&'static str>> {
        let _guard = self.guard();
        let mut settings = self.load_settings()?;
        let mut turned_off = Vec::new();
        for key in refused {
            match key.as_str() {
                "sessions" if settings.upload.groups.sessions => {
                    settings.upload.groups.sessions = false;
                    turned_off.push("sessions");
                }
                "areas" if settings.upload.groups.areas => {
                    settings.upload.groups.areas = false;
                    turned_off.push("areas");
                }
                "levels" if settings.upload.groups.levels => {
                    settings.upload.groups.levels = false;
                    turned_off.push("levels");
                }
                "deaths" if settings.upload.groups.deaths => {
                    settings.upload.groups.deaths = false;
                    turned_off.push("deaths");
                }
                "rewards" if settings.upload.groups.rewards => {
                    settings.upload.groups.rewards = false;
                    turned_off.push("rewards");
                }
                "builds" if settings.upload.groups.builds => {
                    settings.upload.groups.builds = false;
                    turned_off.push("builds");
                }
                _ => {}
            }
        }
        if !turned_off.is_empty() {
            store::write_json(&self.paths.settings(), &settings)?;
        }
        Ok(turned_off)
    }

    pub fn load_progress(&self) -> Result<ProgressState> {
        store::read_json_or_default(&self.paths.progress())
    }

    fn save_progress(&self, progress: &ProgressState) -> Result<()> {
        store::write_json(&self.paths.progress(), progress)
    }

    pub fn load_overlay(&self) -> Result<OverlayConfig> {
        let mut config: OverlayConfig = store::read_json_or_default(&self.paths.overlay())?;
        config
            .widgets
            .entry("vendor".to_owned())
            .or_insert(WidgetPlacement {
                enabled: true,
                x: 70.0,
                y: 55.0,
                width: None,
            });
        Ok(config)
    }

    pub fn set_overlay_config(&self, config: OverlayConfig) -> Result<OverlayConfig> {
        let _guard = self.guard();
        store::write_json(&self.paths.overlay(), &config)?;
        Ok(config)
    }

    pub fn set_overlay_visible(&self, visible: bool) -> Result<OverlayConfig> {
        let _guard = self.guard();
        let mut config = self.load_overlay()?;
        config.visible = visible;
        store::write_json(&self.paths.overlay(), &config)?;
        Ok(config)
    }

    pub fn set_overlay_edit_mode(&self, edit_mode: bool) -> Result<OverlayConfig> {
        let _guard = self.guard();
        let mut config = self.load_overlay()?;
        config.edit_mode = edit_mode;
        store::write_json(&self.paths.overlay(), &config)?;
        Ok(config)
    }

    pub fn ingest_now(&self) -> Result<IngestReport> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        let Some(log) = client_log_path(&settings) else {
            return Ok(IngestReport::default());
        };
        let (report, added_events) = tail::ingest_with_events(&self.paths, &log)?;
        if !added_events.is_empty() {
            let mut progress = self.load_progress()?;
            let mut dirty = false;
            let all_events = self.load_events()?;
            let reduced_for_pin =
                reducer::reduce(&all_events, self.game, &ProgressState::default(), 0);
            if progress.pinned_character.is_none()
                && let Some(name) = reduced_for_pin.character_name
            {
                let identified_in_batch = added_events.iter().any(|event| {
                    matches!(
                        &event.kind,
                        LogEventKind::LevelUp { name: event_name, .. }
                            | LogEventKind::CharacterWhois { name: event_name, .. }
                            if event_name == &name
                    )
                });
                if identified_in_batch {
                    progress.pinned_character = Some(name);
                    dirty = true;
                }
            }
            if settings.auto_select_build {
                let reduced = reducer::reduce(&all_events, self.game, &progress, self.log_now_ms());
                let builds = self.refresh_builds_for(&settings);
                let newly_loaded = added_events
                    .iter()
                    .rev()
                    .find_map(|event| match &event.kind {
                        LogEventKind::BuildLoaded { file_name } => Some(file_name.as_str()),
                        _ => None,
                    });
                let target_loaded = newly_loaded.or_else(|| {
                    progress
                        .selected_build_id
                        .is_none()
                        .then_some(reduced.build_loaded_name.as_deref())
                        .flatten()
                });
                if let Some(loaded_name) = target_loaded
                    && let Some(matched) = find_matching_loaded_build(&builds, loaded_name)
                    && progress.selected_build_id.as_deref() != Some(matched.id.as_str())
                {
                    progress.selected_build_id = Some(matched.id.clone());
                    progress.ticked_step_ids.clear();
                    dirty = true;
                }
                if let Some(level) = reduced.level
                    && advance_variant_for_level(&mut progress, &builds, level)
                {
                    dirty = true;
                }
            }
            if dirty {
                self.save_progress(&progress)?;
            }
        }
        Ok(report)
    }

    pub fn load_events(&self) -> Result<Vec<LogEvent>> {
        let path = self.paths.journal();
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let mut cache = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
                *cache = JournalCache::default();
                return Ok(Vec::new());
            }
            Err(err) => return Err(Error::io(format!("reading {}", path.display()), err)),
        };
        let len = meta.len();
        let modified = meta.modified().ok();
        {
            let cache = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
            if cache.len == len
                && cache.modified == modified
                && (len == 0 || !cache.events.is_empty())
            {
                return Ok(cache.events.clone());
            }
        }
        let events = store::read_jsonl(&path)?;
        let mut cache = self.journal.lock().unwrap_or_else(PoisonError::into_inner);
        cache.len = len;
        cache.modified = modified;
        cache.events.clone_from(&events);
        Ok(events)
    }

    fn load_vetting_entries(&self) -> Result<Vec<VettingEntry>> {
        store::read_jsonl(&self.paths.vetting())
    }

    fn unmatched_lines(entries: Vec<VettingEntry>) -> Vec<UnmatchedLine> {
        entries
            .into_iter()
            .filter_map(|entry| match entry {
                VettingEntry::Unmatched { ts_ms, ts, text } => {
                    Some(UnmatchedLine { ts_ms, ts, text })
                }
                VettingEntry::Signal { .. } => None,
            })
            .collect()
    }

    pub fn log_now_ms(&self) -> i64 {
        let state: TailState =
            store::read_json_or_default(&self.paths.tail_state()).unwrap_or_default();
        system_now_ms() + state.tz_offset_ms
    }

    pub fn refresh_builds(&self) -> Result<Vec<BuildSummary>> {
        let settings = self.load_settings()?;
        Ok(self.refresh_builds_for(&settings))
    }

    fn refresh_builds_for(&self, settings: &Settings) -> Vec<BuildSummary> {
        let docs = settings.docs_dir.as_deref().map(Path::new);
        let pob = settings.pob_dir.as_deref().map(Path::new);
        let imported = self.paths.builds_dir();
        let mut catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        catalog.refresh(self.game, docs, pob, Some(&imported))
    }

    fn catalog_active(&self, build_id: &str) -> Option<ActiveBuild> {
        let catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        catalog.active(build_id)
    }

    fn catalog_path(&self, build_id: &str) -> Option<PathBuf> {
        let catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        catalog.path_for(build_id)
    }

    pub fn active_build(&self) -> Result<Option<ActiveBuild>> {
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        let progress = self.load_progress()?;
        Ok(progress
            .selected_build_id
            .as_deref()
            .and_then(|id| self.catalog_active(id)))
    }

    pub fn run_state(&self) -> Result<RunState> {
        let progress = self.load_progress()?;
        let events = self.load_events()?;
        Ok(reducer::reduce(
            &events,
            self.game,
            &progress,
            self.log_now_ms(),
        ))
    }

    fn health(&self, settings: &Settings, builds: &[BuildSummary]) -> HealthInfo {
        let log = client_log_path(settings);
        let client_log_found = log.as_deref().is_some_and(Path::is_file);
        let ini = settings
            .docs_dir
            .as_deref()
            .map(|dir| tail::read_config_ini(Path::new(dir)))
            .unwrap_or_default();
        let state: TailState =
            store::read_json_or_default(&self.paths.tail_state()).unwrap_or_default();
        let art_pack_count = count_art_files(&self.paths.art_dir());
        let count_of = |format: BuildFormat| {
            builds
                .iter()
                .filter(|build| !build.imported && build.format == format)
                .count() as u32
        };
        HealthInfo {
            client_log_found,
            client_log_path: log.map(|path| path.to_string_lossy().into_owned()),
            dialogue_to_chat_on: ini.dialogue_to_chat,
            config_ini_found: ini.found,
            config_filter_id: ini.item_filter,
            local_filters: list_local_filters(settings.docs_dir.as_deref().map(Path::new)),
            build_count: count_of(BuildFormat::Build),
            pob_count: count_of(BuildFormat::Pob2),
            art_pack_count,
            watching: settings.watch && client_log_found,
            last_read_ts_ms: state.last_line_ts,
            hotkey_errors: std::collections::BTreeMap::new(),
        }
    }

    pub fn load_snapshot(&self) -> Result<AppSnapshot> {
        let settings = self.load_settings()?;
        let mut progress = self.load_progress()?;
        let events = self.load_events()?;
        let unmatched = Self::unmatched_lines(self.load_vetting_entries()?);
        let run = reducer::reduce(&events, self.game, &progress, self.log_now_ms());
        let builds = self.refresh_builds_for(&settings);
        let active_build = progress
            .selected_build_id
            .as_deref()
            .and_then(|id| self.catalog_active(id))
            .map(|mut build| {
                builds::apply_auto_ticks(&mut build, &run);
                if let Some(custom) = progress.custom_vendor_regexes.get(&build.id) {
                    build.vendor_regexes.retain(|item| item.pattern != *custom);
                    build.vendor_regexes.insert(
                        0,
                        VendorRegex {
                            label: "Vendor regex".to_owned(),
                            pattern: custom.clone(),
                            source: "custom".to_owned(),
                        },
                    );
                }
                if let Some(custom_filter) = progress.custom_loot_filters.get(&build.id) {
                    build.loot_filters.retain(|item| item.url != *custom_filter);
                    build.loot_filters.insert(
                        0,
                        LootFilterRef {
                            label: "Custom loot filter".to_owned(),
                            url: custom_filter.clone(),
                        },
                    );
                }
                build
            });
        for tree in &self.game.atlas {
            progress.atlas_counts.entry(tree.id.clone()).or_insert(0);
        }
        Ok(AppSnapshot {
            health: self.health(&settings, &builds),
            updater: UpdaterStatus::baseline(settings.track.as_deref()),
            settings,
            run,
            builds,
            active_build,
            progress,
            overlay: self.load_overlay()?,
            last_graded_item: store::read_json_opt(&self.paths.last_item())?,
            vetting: reducer::build_vetting(&events, &unmatched),
        })
    }

    pub fn select_build(&self, build_id: &str) -> Result<ProgressState> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        if self.catalog_active(build_id).is_none() {
            return Err(Error::message(format!("unknown build id {build_id}")));
        }
        let mut progress = self.load_progress()?;
        progress.selected_build_id = Some(build_id.to_owned());
        progress.ticked_step_ids.clear();
        self.save_progress(&progress)?;
        Ok(progress)
    }

    fn select_imported_file(&self, path: &Path) -> Result<BuildSummary> {
        let settings = self.load_settings()?;
        let builds = self.refresh_builds_for(&settings);
        let id = builds::build_id(path);
        let summary = builds
            .into_iter()
            .find(|build| build.id == id)
            .ok_or_else(|| Error::message("Imported build could not be loaded after saving."))?;
        let mut progress = self.load_progress()?;
        progress.selected_build_id = Some(summary.id.clone());
        progress.ticked_step_ids.clear();
        self.save_progress(&progress)?;
        Ok(summary)
    }

    fn save_pob_xml_locked(
        &self,
        xml: &str,
        name: Option<&str>,
        source_key: Option<&str>,
    ) -> Result<PathBuf> {
        let trimmed = xml.trim_start_matches('\u{feff}').trim();
        let title = name
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| import::derive_pob_name(trimmed, "Imported PoB2 Build"));
        let stem = safe_display_stem(&title, "Imported PoB2 Build");
        let tag = builds::short_hash(source_key.unwrap_or(trimmed));
        let suffix = format!("--{tag}.xml");
        let path = self.paths.builds_dir().join(format!("{stem}{suffix}"));
        builds::load_pob_text(
            self.game,
            trimmed,
            builds::build_id(&path),
            path.to_string_lossy().into_owned(),
            stem,
        )?;
        if source_key.is_some()
            && let Ok(entries) = fs::read_dir(self.paths.builds_dir())
        {
            for entry in entries.filter_map(std::result::Result::ok) {
                let candidate = entry.path();
                if candidate != path
                    && candidate.is_file()
                    && candidate
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(&suffix))
                {
                    let _ = fs::remove_file(candidate);
                }
            }
        }
        store::write_atomic(&path, trimmed.as_bytes())?;
        Ok(path)
    }

    pub fn import_pob_xml(
        &self,
        xml: &str,
        name: Option<&str>,
        source_key: Option<&str>,
    ) -> Result<BuildSummary> {
        let _guard = self.guard();
        let path = self.save_pob_xml_locked(xml, name, source_key)?;
        self.select_imported_file(&path)
    }

    pub fn import_pob_code(
        &self,
        code: &str,
        name: Option<&str>,
        source_key: Option<&str>,
    ) -> Result<BuildSummary> {
        let xml = import::decode_pob_code(code)?;
        self.import_pob_xml(&xml, name, source_key)
    }

    fn save_planner_json_locked(&self, json: &str, name: Option<&str>) -> Result<PathBuf> {
        let trimmed = json.trim_start_matches('\u{feff}').trim();
        let mut parsed: serde_json::Value =
            serde_json::from_str(trimmed).map_err(|err| Error::json("parsing .build JSON", err))?;
        if let Some(custom) = name.map(str::trim).filter(|value| !value.is_empty())
            && let Some(obj) = parsed.as_object_mut()
        {
            obj.insert(
                "name".to_owned(),
                serde_json::Value::String(custom.to_owned()),
            );
        }
        let derived = parsed
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("Imported Build");
        let stem = safe_display_stem(derived, "Imported Build");
        let serialized = serde_json::to_string_pretty(&parsed)
            .map_err(|err| Error::json("encoding .build JSON", err))?;
        let tag = builds::short_hash(&serialized);
        let path = self.paths.builds_dir().join(format!("{stem}--{tag}.build"));
        builds::load_planner_text(
            self.game,
            &serialized,
            builds::build_id(&path),
            path.to_string_lossy().into_owned(),
            stem,
        )?;
        store::write_atomic(&path, serialized.as_bytes())?;
        Ok(path)
    }

    pub fn import_planner_json(&self, json: &str, name: Option<&str>) -> Result<BuildSummary> {
        let _guard = self.guard();
        let path = self.save_planner_json_locked(json, name)?;
        self.select_imported_file(&path)
    }

    pub fn import_maxroll_build(&self, imported: &ImportedMaxrollBuild) -> Result<BuildSummary> {
        let id_slug = import::safe_file_slug(&imported.planner_id);
        let prof_slug = import::safe_file_slug(&imported.profile_name);
        let identity = format!(
            "{}|{}|{}|{}",
            imported
                .source_url
                .as_deref()
                .unwrap_or(&imported.planner_id),
            imported.profile_index,
            imported.name,
            imported.profile_name
        );
        let tag = builds::short_hash(&identity);
        let path = self.paths.builds_dir().join(format!(
            "maxroll-{id_slug}-p{}-{prof_slug}--{tag}.maxroll.json",
            imported.profile_index
        ));
        builds::load_maxroll_value(
            self.game,
            imported,
            builds::build_id(&path),
            path.to_string_lossy().into_owned(),
        )?;
        let _guard = self.guard();
        store::write_json(&path, imported)?;
        self.select_imported_file(&path)
    }

    pub fn import_file_bytes(
        &self,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(Vec<BuildSummary>, BuildSummary)> {
        if bytes.len() > import::MAX_IMPORT_XML_BYTES {
            return Err(Error::message(
                "Uploaded build file exceeds 8 MB size limit.",
            ));
        }
        let is_zip = Path::new(file_name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            || bytes.starts_with(&[0x50, 0x4b, 0x03, 0x04]);
        if !is_zip {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| Error::message("Uploaded build file is not valid UTF-8 text."))?;
            let stem = Path::new(file_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty());
            let trimmed = text.trim_start_matches('\u{feff}').trim();
            let fallback = if trimmed.starts_with('{') && json_has_name(trimmed) {
                None
            } else {
                stem
            };
            let summary = self.import_inline(text, fallback, None)?;
            return Ok((vec![summary.clone()], summary));
        }

        let entries = import::extract_zip_build_entries(bytes)?;
        let _guard = self.guard();
        let mut saved_paths = Vec::new();
        for (entry_name, text) in entries {
            let stem = Path::new(&entry_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.trim().is_empty());
            let trimmed = text.trim_start_matches('\u{feff}').trim();
            let saved = if trimmed.starts_with("<PathOfBuilding2")
                || (trimmed.starts_with("<?xml") && trimmed.contains("<PathOfBuilding2"))
            {
                self.save_pob_xml_locked(trimmed, stem, None).ok()
            } else if trimmed.starts_with('{') {
                let fallback = if json_has_name(trimmed) { None } else { stem };
                self.save_planner_json_locked(trimmed, fallback).ok()
            } else {
                None
            };
            if let Some(path) = saved
                && !saved_paths.contains(&path)
            {
                saved_paths.push(path);
            }
        }
        if saved_paths.is_empty() {
            return Err(Error::message(
                "No valid Path of Exile 2 .build or PoB2 .xml files found inside ZIP archive.",
            ));
        }
        let settings = self.load_settings()?;
        let catalog = self.refresh_builds_for(&settings);
        let mut imported = Vec::new();
        for path in &saved_paths {
            let id = builds::build_id(path);
            if let Some(summary) = catalog.iter().find(|build| build.id == id) {
                imported.push(summary.clone());
            }
        }
        if imported.is_empty() {
            return Err(Error::message("Imported builds could not be loaded."));
        }
        let current_level = self.load_progress().ok().and_then(|progress| {
            let events = self.load_events().ok()?;
            reducer::reduce(&events, self.game, &progress, self.log_now_ms()).level
        });
        let chosen = current_level
            .and_then(|lvl| {
                imported.iter().find(|build| {
                    import::parse_level_range_hint(&build.name)
                        .is_some_and(|(lo, hi)| lvl >= lo && lvl <= hi)
                })
            })
            .or_else(|| imported.first())
            .cloned()
            .ok_or_else(|| Error::message("Imported builds list was empty."))?;
        let mut progress = self.load_progress()?;
        progress.selected_build_id = Some(chosen.id.clone());
        progress.ticked_step_ids.clear();
        self.save_progress(&progress)?;
        Ok((imported, chosen))
    }

    pub fn import_inline(
        &self,
        input: &str,
        name: Option<&str>,
        profile: Option<&str>,
    ) -> Result<BuildSummary> {
        match import::classify_source(input)? {
            ImportSource::InlinePobXml(xml) => self.import_pob_xml(&xml, name, None),
            ImportSource::InlinePobCode(code) => self.import_pob_code(&code, name, None),
            ImportSource::InlineJson(json) => {
                if let Ok(guide) = import::parse_maxroll_planner_json(&json, None) {
                    let profiles = import::list_maxroll_profiles(self.game, &guide);
                    let index = match profile.map(str::trim).filter(|value| !value.is_empty()) {
                        None => 0,
                        Some(wanted) => wanted
                            .parse::<usize>()
                            .ok()
                            .filter(|&idx| idx < profiles.len())
                            .or_else(|| {
                                profiles
                                    .iter()
                                    .find(|p| p.name.eq_ignore_ascii_case(wanted))
                                    .map(|p| p.index)
                            })
                            .ok_or_else(|| {
                                Error::message(format!("unknown Maxroll profile {wanted}"))
                            })?,
                    };
                    let mut selected = import::select_maxroll_profile(&guide, index)?;
                    if let Some(custom) = name.map(str::trim).filter(|value| !value.is_empty()) {
                        selected.name = custom.to_owned();
                    }
                    self.import_maxroll_build(&selected)
                } else {
                    self.import_planner_json(&json, name)
                }
            }
            ImportSource::MobalyticsBlocked => Err(Error::message(import::MOBALYTICS_BLOCKED_MSG)),
            ImportSource::UnsupportedUrl { host } => Err(Error::message(format!(
                "Direct URL import is not supported for {host}. Use a Maxroll, poe.ninja, or pobb.in PoE2 URL, a PoB2 share code, or .build JSON."
            ))),
            ImportSource::MaxrollGuideUrl { .. }
            | ImportSource::MaxrollPlannerUrl { .. }
            | ImportSource::PobbinUrl { .. }
            | ImportSource::PoeNinjaCharacterUrl { .. }
            | ImportSource::PoeNinjaPobUrl { .. } => Err(Error::message(
                "Remote URL imports run in the desktop app; pipe PoB2 code, XML, .build JSON, or Maxroll planner JSON to stdin for the CLI.",
            )),
        }
    }

    pub fn delete_imported_build(&self, build_id: &str) -> Result<()> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        let path = self
            .catalog_path(build_id)
            .ok_or_else(|| Error::message(format!("unknown build id {build_id}")))?;
        let builds_root = fs::canonicalize(self.paths.builds_dir())
            .map_err(|_| Error::message("Only imported builds can be removed."))?;
        let target = fs::canonicalize(&path)
            .map_err(|err| Error::io(format!("locating {}", path.display()), err))?;
        if target.parent() != Some(builds_root.as_path()) {
            return Err(Error::message("Only imported builds can be removed."));
        }
        fs::remove_file(&target)
            .map_err(|err| Error::io(format!("removing {}", target.display()), err))?;
        let mut progress = self.load_progress()?;
        if progress.selected_build_id.as_deref() == Some(build_id) {
            progress.selected_build_id = None;
            progress.ticked_step_ids.clear();
        }
        progress.custom_vendor_regexes.remove(build_id);
        progress.custom_loot_filters.remove(build_id);
        self.save_progress(&progress)?;
        self.refresh_builds_for(&settings);
        Ok(())
    }

    pub fn set_build_vendor_regex(
        &self,
        build_id: &str,
        pattern: Option<String>,
    ) -> Result<ProgressState> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        if self.catalog_active(build_id).is_none() {
            return Err(Error::message(format!("unknown build id {build_id}")));
        }
        let mut progress = self.load_progress()?;
        match pattern
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(trimmed) => {
                if trimmed.chars().count() > 250 {
                    return Err(Error::message(
                        "Vendor regex must be 250 characters or fewer (Path of Exile 2 search bar limit).",
                    ));
                }
                if trimmed.chars().any(char::is_control) {
                    return Err(Error::message(
                        "Vendor regex cannot contain control characters or line breaks.",
                    ));
                }
                progress
                    .custom_vendor_regexes
                    .insert(build_id.to_owned(), trimmed.to_owned());
            }
            None => {
                progress.custom_vendor_regexes.remove(build_id);
            }
        }
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn set_build_loot_filter(
        &self,
        build_id: &str,
        url: Option<String>,
    ) -> Result<ProgressState> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        if self.catalog_active(build_id).is_none() {
            return Err(Error::message(format!("unknown build id {build_id}")));
        }
        let mut progress = self.load_progress()?;
        match url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(trimmed) => {
                if trimmed.chars().count() > 300
                    || trimmed.chars().any(char::is_control)
                    || !trimmed.to_ascii_lowercase().starts_with("https://")
                {
                    return Err(Error::message(
                        "Loot filter link must be an https:// URL (300 characters or fewer).",
                    ));
                }
                progress
                    .custom_loot_filters
                    .insert(build_id.to_owned(), trimmed.to_owned());
            }
            None => {
                progress.custom_loot_filters.remove(build_id);
            }
        }
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn tick_step(&self, step_id: &str, on: bool) -> Result<ProgressState> {
        let _guard = self.guard();
        let mut progress = self.load_progress()?;
        progress.ticked_step_ids.retain(|known| known != step_id);
        if on {
            progress.ticked_step_ids.push(step_id.to_owned());
        }
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn tick_all_due(&self) -> Result<ProgressState> {
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        let mut progress = self.load_progress()?;
        let run = self.run_state()?;
        let Some(level) = run.level else {
            return Ok(progress);
        };
        let due: Vec<String> = progress
            .selected_build_id
            .as_deref()
            .and_then(|id| self.catalog_active(id))
            .map(|build| {
                build
                    .steps
                    .into_iter()
                    .filter(|step| step.level <= level)
                    .map(|step| step.id)
                    .collect()
            })
            .unwrap_or_default();
        for id in due {
            if !progress.ticked_step_ids.contains(&id) {
                progress.ticked_step_ids.push(id);
            }
        }
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn toggle_campaign_bonus(&self, stop_id: &str, claimed: bool) -> Result<ProgressState> {
        let _guard = self.guard();
        let valid = self
            .game
            .stops
            .iter()
            .any(|stop| stop.id == stop_id && stop.reward.is_some());
        if !valid {
            return Err(Error::message(format!(
                "unknown campaign bonus stop {stop_id}"
            )));
        }
        let mut progress = self.load_progress()?;
        let events = self.load_events()?;
        let run = reducer::reduce(&events, self.game, &progress, self.log_now_ms());
        let char_key = reducer::bonus_character_key(
            progress.pinned_character.as_deref(),
            run.character_name.as_deref(),
        );
        progress
            .claimed_bonuses
            .entry(char_key)
            .or_default()
            .insert(stop_id.to_owned(), claimed);
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn set_atlas(&self, tree_id: &str, delta: i32) -> Result<ProgressState> {
        let _guard = self.guard();
        let Some(tree) = self.game.atlas.iter().find(|tree| tree.id == tree_id) else {
            return Err(Error::message(format!("unknown atlas tree {tree_id}")));
        };
        let mut progress = self.load_progress()?;
        let current = i64::from(progress.atlas_counts.get(tree_id).copied().unwrap_or(0));
        let next = (current + i64::from(delta)).clamp(0, i64::from(tree.notables));
        progress
            .atlas_counts
            .insert(tree_id.to_owned(), u32::try_from(next).unwrap_or(0));
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn set_manual_level(&self, level: Option<u8>) -> Result<ProgressState> {
        let _guard = self.guard();
        let mut progress = self.load_progress()?;
        match level {
            Some(value) => {
                if !(1..=MAX_LEVEL).contains(&value) {
                    return Err(Error::message("level must be between 1 and 100"));
                }
                progress.manual_level_override = Some(value);
                progress.manual_level_set_ms = Some(self.log_now_ms());
            }
            None => {
                progress.manual_level_override = None;
                progress.manual_level_set_ms = None;
            }
        }
        let settings = self.load_settings()?;
        if settings.auto_select_build
            && let Some(value) = progress.manual_level_override
        {
            let builds = self.refresh_builds_for(&settings);
            advance_variant_for_level(&mut progress, &builds, value);
        }
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn set_pinned_character(&self, name: Option<String>) -> Result<ProgressState> {
        let _guard = self.guard();
        let mut progress = self.load_progress()?;
        progress.pinned_character = name.and_then(|value| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        });
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn reset_progress(&self) -> Result<ProgressState> {
        let _guard = self.guard();
        let previous = self.load_progress()?;
        let progress = ProgressState {
            selected_build_id: previous.selected_build_id,
            ..ProgressState::default()
        };
        self.save_progress(&progress)?;
        Ok(progress)
    }

    pub fn grade_item_text(&self, raw: &str) -> Result<Option<ItemGrade>> {
        let Some(item) = grader::parse_item(raw) else {
            return Ok(None);
        };
        let _guard = self.guard();
        let settings = self.load_settings()?;
        self.refresh_builds_for(&settings);
        let progress = self.load_progress()?;
        let active = progress
            .selected_build_id
            .as_deref()
            .and_then(|id| self.catalog_active(id));
        let grade = grader::grade(&item, active.as_ref());
        store::write_json(&self.paths.last_item(), &grade)?;
        Ok(Some(grade))
    }

    pub fn vetting_report(&self) -> Result<VettingReport> {
        let events = self.load_events()?;
        let unmatched = Self::unmatched_lines(self.load_vetting_entries()?);
        Ok(reducer::build_vetting(&events, &unmatched))
    }

    pub fn export_vetting_report(&self) -> Result<PathBuf> {
        let _guard = self.guard();
        let report = self.vetting_report()?;
        let path = self.paths.vetting_report();
        store::write_json(&path, &report)?;
        Ok(path)
    }

    pub fn read_art_sheet(&self, sheet: &str) -> Result<Option<String>> {
        let Some(mime) = art_mime(sheet)
            .filter(|mime| valid_art_key(sheet) && matches!(*mime, "image/webp" | "image/png"))
        else {
            return Ok(None);
        };
        let path = self.paths.art_dir().join("ggg").join(sheet);
        if !fs::metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_ART_BYTES) {
            return Ok(None);
        }
        let bytes =
            fs::read(&path).map_err(|err| Error::io(format!("reading {}", path.display()), err))?;
        Ok(Some(format!(
            "data:{mime};base64,{}",
            base64_encode(&bytes)
        )))
    }

    pub fn read_local_art(&self, key: &str) -> Result<Option<String>> {
        let Some(mime) = art_mime(key).filter(|_| valid_art_key(key)) else {
            return Ok(None);
        };
        let root = self.paths.art_dir();
        let candidates = [root.join(key), root.join("items").join(key)];
        let Some(path) = candidates.into_iter().find(|candidate| {
            fs::metadata(candidate).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_ART_BYTES)
        }) else {
            return Ok(None);
        };
        let bytes =
            fs::read(&path).map_err(|err| Error::io(format!("reading {}", path.display()), err))?;
        Ok(Some(format!(
            "data:{mime};base64,{}",
            base64_encode(&bytes)
        )))
    }
}

fn json_has_name(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|val| {
            val.get("name")
                .and_then(serde_json::Value::as_str)
                .map(|name| !name.trim().is_empty())
        })
        .unwrap_or(false)
}

fn normalized_build_stem(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(raw)
        .trim();
    let without_ext = base
        .strip_suffix(".maxroll.json")
        .or_else(|| Path::new(base).file_stem().and_then(|stem| stem.to_str()))
        .unwrap_or(base);
    let without_tag = match without_ext.rsplit_once("--") {
        Some((head, tail))
            if !head.is_empty()
                && tail.len() == 8
                && tail.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            head
        }
        _ => without_ext,
    };
    without_tag.trim().to_ascii_lowercase()
}

fn find_matching_loaded_build<'a>(
    builds: &'a [BuildSummary],
    loaded_name: &str,
) -> Option<&'a BuildSummary> {
    let needle = normalized_build_stem(loaded_name);
    if needle.is_empty() {
        return None;
    }
    builds
        .iter()
        .find(|build| normalized_build_stem(&build.path) == needle)
        .or_else(|| {
            builds
                .iter()
                .find(|build| build.name.trim().to_ascii_lowercase() == needle)
        })
}

fn advance_variant_for_level(
    progress: &mut ProgressState,
    builds: &[BuildSummary],
    level: u8,
) -> bool {
    let Some(current_id) = progress.selected_build_id.as_deref() else {
        return false;
    };
    let Some(current) = builds.iter().find(|build| build.id == current_id) else {
        return false;
    };
    let Some((lo, hi)) = import::parse_level_range_hint(&current.name) else {
        return false;
    };
    if level >= lo && level <= hi {
        return false;
    }
    let Some(family) = import::variant_family_key(&current.name, current.source_url.as_deref())
    else {
        return false;
    };
    let Some(next) = builds.iter().find(|candidate| {
        candidate.id != current.id
            && import::variant_family_key(&candidate.name, candidate.source_url.as_deref())
                .as_deref()
                == Some(family.as_str())
            && import::parse_level_range_hint(&candidate.name)
                .is_some_and(|(cand_lo, cand_hi)| level >= cand_lo && level <= cand_hi)
    }) else {
        return false;
    };
    progress.selected_build_id = Some(next.id.clone());
    progress.ticked_step_ids.clear();
    true
}
