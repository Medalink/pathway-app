use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::builds::{self, BuildCatalog};
use crate::discover;
use crate::error::{Error, Result};
use crate::game_data::GameData;
use crate::grader;
use crate::model::{
    ActiveBuild, AppSnapshot, BuildFormat, BuildSummary, DiscoveredPaths, HealthInfo, ItemGrade,
    LogEvent, LogEventKind, OverlayConfig, ProgressState, RunState, Settings, SettingsPatch,
    UnmatchedLine, UpdaterStatus, VettingEntry, VettingReport,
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

    pub fn load_progress(&self) -> Result<ProgressState> {
        store::read_json_or_default(&self.paths.progress())
    }

    fn save_progress(&self, progress: &ProgressState) -> Result<()> {
        store::write_json(&self.paths.progress(), progress)
    }

    pub fn load_overlay(&self) -> Result<OverlayConfig> {
        store::read_json_or_default(&self.paths.overlay())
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
            if progress.pinned_character.is_none() {
                let all_events = self.load_events()?;
                let reduced = reducer::reduce(&all_events, self.game, &ProgressState::default(), 0);
                if let Some(name) = reduced.character_name {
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
                        self.save_progress(&progress)?;
                    }
                }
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
        let mut catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        catalog.refresh(self.game, docs, pob)
    }

    fn catalog_active(&self, build_id: &str) -> Option<ActiveBuild> {
        let catalog = self.catalog.lock().unwrap_or_else(PoisonError::into_inner);
        catalog.active(build_id)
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
            builds.iter().filter(|build| build.format == format).count() as u32
        };
        HealthInfo {
            client_log_found,
            client_log_path: log.map(|path| path.to_string_lossy().into_owned()),
            dialogue_to_chat_on: ini.dialogue_to_chat,
            config_ini_found: ini.found,
            build_count: count_of(BuildFormat::Build),
            pob_count: count_of(BuildFormat::Pob2),
            art_pack_count,
            watching: settings.watch && client_log_found,
            last_read_ts_ms: state.last_line_ts,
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
