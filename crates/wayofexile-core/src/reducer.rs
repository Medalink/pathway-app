use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use crate::game_data::{GameData, safe_band, xp_penalty_pct};
use crate::model::{
    ChatCommandKind, LevelSource, LevelTime, LogEvent, LogEventKind, ProgressState, RecentLogLine,
    RunState, UnmatchedLine, VettingReport, VettingSignal,
};

const STALE_TAIL_MS: i64 = 30 * 60 * 1000;
const MAX_RECENT_LINES: usize = 60;
const RATE_WINDOW_LEVELS: usize = 3;
const MAX_REPORT_UNMATCHED: usize = 200;
const MAX_LEVEL: u8 = 100;
const CHARACTER_SELECT_AREA: &str = "CharacterSelect";

pub const SIGNAL_TABLE: [(&str, &str); 15] = [
    ("session_start", "Log file opening"),
    ("patch_version", "Patch version"),
    ("area_entered", "Area generation"),
    ("scene_changed", "Scene name"),
    ("loading_screen", "Loading duration"),
    ("level_up", "Character level-up"),
    ("death", "Character slain"),
    ("passive_allocated", "Passive allocation"),
    ("points_received", "Skill or Atlas points"),
    ("reward_received", "Permanent reward"),
    ("npc_dialogue", "NPC dialogue"),
    ("chat_command", "/played, /deaths, /kills, /whois"),
    ("build_loaded", "BuildPlanner load"),
    ("filter_loaded", "Item Filter reload"),
    ("window_focus", "Window focus"),
];

pub fn signal_of(kind: &LogEventKind) -> (&'static str, Option<String>) {
    match kind {
        LogEventKind::SessionStart => ("session_start", None),
        LogEventKind::PatchVersion { version } => ("patch_version", Some(version.clone())),
        LogEventKind::AreaEntered { area_id, .. } => ("area_entered", Some(area_id.clone())),
        LogEventKind::SceneChanged { name } => ("scene_changed", Some(name.clone())),
        LogEventKind::LoadingScreen { name, .. } => ("loading_screen", Some(name.clone())),
        LogEventKind::LevelUp { level, .. } => ("level_up", Some(format!("level {level}"))),
        LogEventKind::CharacterWhois { .. } => ("chat_command", Some("whois".to_owned())),
        LogEventKind::Death { .. } => ("death", None),
        LogEventKind::PassiveAllocated { name, .. }
        | LogEventKind::PassiveUnallocated { name, .. } => {
            ("passive_allocated", Some(name.clone()))
        }
        LogEventKind::PointsReceived { count, points } => {
            ("points_received", Some(format!("{count} {points}")))
        }
        LogEventKind::RewardReceived { bonus } => ("reward_received", Some(bonus.clone())),
        LogEventKind::NpcDialogue { speaker, .. } => ("npc_dialogue", Some(speaker.clone())),
        LogEventKind::ChatCommandReply { command, .. } => {
            ("chat_command", Some(command_label(*command).to_owned()))
        }
        LogEventKind::BuildLoaded { file_name } => {
            let extension = Path::new(file_name)
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("build");
            ("build_loaded", Some(format!("*.{extension}")))
        }
        LogEventKind::FilterLoaded { ok, .. } => (
            "filter_loaded",
            Some(if *ok { "ok" } else { "failed" }.to_owned()),
        ),
        LogEventKind::WindowFocus { focused } => (
            "window_focus",
            Some(if *focused { "focused" } else { "unfocused" }.to_owned()),
        ),
    }
}

fn command_label(command: ChatCommandKind) -> &'static str {
    match command {
        ChatCommandKind::Kills => "kills",
        ChatCommandKind::Deaths => "deaths",
        ChatCommandKind::Played => "played",
        ChatCommandKind::Remaining => "remaining",
    }
}

pub fn describe(kind: &LogEventKind) -> (&'static str, String) {
    match kind {
        LogEventKind::SessionStart => ("session", "Log file opening".to_owned()),
        LogEventKind::PatchVersion { version } => ("patch", format!("Patch {version}")),
        LogEventKind::AreaEntered { level, area_id, .. } => (
            "area",
            format!("Generating level {level} area \"{area_id}\""),
        ),
        LogEventKind::SceneChanged { name } => ("scene", name.clone()),
        LogEventKind::LoadingScreen { name, secs } => {
            ("loading", format!("{name} loaded in {secs:.1}s"))
        }
        LogEventKind::BuildLoaded { file_name } => ("build", format!("Loaded build {file_name}")),
        LogEventKind::FilterLoaded { id, ok } => (
            "filter",
            format!("Filter {id} {}", if *ok { "reloaded" } else { "failed" }),
        ),
        LogEventKind::WindowFocus { focused } => (
            "focus",
            if *focused {
                "Gained focus"
            } else {
                "Lost focus"
            }
            .to_owned(),
        ),
        LogEventKind::LevelUp { name, class, level } => {
            ("level", format!("{name} ({class}) is now level {level}"))
        }
        LogEventKind::CharacterWhois {
            name, class, level, ..
        } => ("whois", format!("{name} ({class}) is level {level}")),
        LogEventKind::Death { name } => ("death", format!("{name} has been slain.")),
        LogEventKind::PassiveAllocated { name, .. } => ("passive", format!("Allocated {name}")),
        LogEventKind::PassiveUnallocated { name, .. } => ("passive", format!("Unallocated {name}")),
        LogEventKind::PointsReceived { count, points } => {
            ("points", format!("Received {count} {points} Skill Points"))
        }
        LogEventKind::RewardReceived { bonus } => ("reward", format!("Received {bonus}")),
        LogEventKind::ChatCommandReply { command, value } => {
            ("command", format!("{}: {value}", command_label(*command)))
        }
        LogEventKind::NpcDialogue { speaker, snippet } => ("npc", format!("{speaker}: {snippet}")),
    }
}

struct LevelRecord {
    level: u8,
    active_ms: i64,
    deaths: u32,
}

struct Machine<'a> {
    game: &'a GameData,
    pinned: Option<String>,
    identified: bool,
    foreign_seen: bool,
    active_is_foreign: bool,
    any_event: bool,
    patch: Option<String>,
    character: Option<String>,
    class: Option<String>,
    level: Option<u8>,
    level_from_log: bool,
    level_start_certain: bool,
    own_levelups: u32,
    last_own_levelup_ts: Option<i64>,
    pending_reset: bool,
    focused: bool,
    prev_ts: Option<i64>,
    last_ts: i64,
    marker_active_ms: i64,
    level_active_ms: i64,
    session_active_ms: i64,
    area_active_ms: i64,
    area_id: Option<String>,
    area_level: Option<u8>,
    scene_name: Option<String>,
    visited: Vec<String>,
    load_secs: f64,
    deaths: u32,
    deaths_confirmed: bool,
    marker_deaths: Option<u32>,
    level_deaths: u32,
    records: Vec<LevelRecord>,
    rewards: Vec<String>,
    passives: Vec<String>,
    build_loaded: Option<String>,
    filter_id: Option<String>,
    filter_ok: Option<bool>,
    recent: VecDeque<RecentLogLine>,
}

impl<'a> Machine<'a> {
    fn new(game: &'a GameData, pinned: Option<&str>) -> Self {
        let pinned = pinned.map(str::to_owned);
        Self {
            game,
            character: pinned.clone(),
            pinned,
            identified: false,
            foreign_seen: false,
            active_is_foreign: false,
            any_event: false,
            patch: None,
            class: None,
            level: None,
            level_from_log: false,
            level_start_certain: false,
            own_levelups: 0,
            last_own_levelup_ts: None,
            pending_reset: false,
            focused: true,
            prev_ts: None,
            last_ts: 0,
            marker_active_ms: 0,
            level_active_ms: 0,
            session_active_ms: 0,
            area_active_ms: 0,
            area_id: None,
            area_level: None,
            scene_name: None,
            visited: Vec::new(),
            load_secs: 0.0,
            deaths: 0,
            deaths_confirmed: false,
            marker_deaths: None,
            level_deaths: 0,
            records: Vec::new(),
            rewards: Vec::new(),
            passives: Vec::new(),
            build_loaded: None,
            filter_id: None,
            filter_ok: None,
            recent: VecDeque::new(),
        }
    }

    fn advance(&mut self, ts_ms: i64) {
        if let Some(prev) = self.prev_ts {
            let elapsed = (ts_ms - prev).max(0);
            if self.focused {
                self.marker_active_ms += elapsed;
                self.level_active_ms += elapsed;
                self.session_active_ms += elapsed;
                self.area_active_ms += elapsed;
            }
        }
        self.prev_ts = Some(ts_ms);
        self.last_ts = self.last_ts.max(ts_ms);
    }

    fn push_recent(&mut self, ts: &str, kind: &str, text: String) {
        if self.recent.len() == MAX_RECENT_LINES {
            self.recent.pop_front();
        }
        self.recent.push_back(RecentLogLine {
            ts: ts.to_owned(),
            kind: kind.to_owned(),
            text,
        });
    }

    fn is_safe_or_blank_area(&self, id: &str) -> bool {
        self.game
            .area(id)
            .is_some_and(|area| area.is_town || area.is_hideout || area.level == 0)
    }

    fn reset_character_stats(&mut self) {
        self.level = None;
        self.level_from_log = false;
        self.level_start_certain = false;
        self.own_levelups = 0;
        self.last_own_levelup_ts = None;
        self.records.clear();
        if self.pinned.is_none() {
            self.deaths = self.marker_deaths.unwrap_or(0);
            self.deaths_confirmed = self.marker_deaths.is_some();
            self.level_deaths = 0;
        }
        self.rewards.clear();
        self.passives.clear();
        self.visited.clear();
        self.level_active_ms = self.marker_active_ms;
        if let Some(area) = self.area_id.clone()
            && !self.is_safe_or_blank_area(&area)
        {
            self.visited.push(area);
        }
    }

    fn apply(&mut self, event: &LogEvent) {
        self.any_event = true;
        if matches!(event.kind, LogEventKind::SessionStart) {
            self.prev_ts = Some(event.ts_ms);
            self.last_ts = self.last_ts.max(event.ts_ms);
        } else {
            self.advance(event.ts_ms);
        }
        let (recent_kind, recent_text) = describe(&event.kind);
        let mut show_recent = !matches!(
            event.kind,
            LogEventKind::SceneChanged { .. }
                | LogEventKind::WindowFocus { .. }
                | LogEventKind::LoadingScreen { .. }
        );
        match &event.kind {
            LogEventKind::SessionStart => self.start_session(),
            LogEventKind::PatchVersion { version } => self.patch = Some(version.clone()),
            LogEventKind::AreaEntered { level, area_id, .. } => self.enter_area(*level, area_id),
            LogEventKind::SceneChanged { name } => self.scene_name = Some(name.clone()),
            LogEventKind::LoadingScreen { secs, .. } => self.load_secs += secs,
            LogEventKind::BuildLoaded { file_name } => self.build_loaded = Some(file_name.clone()),
            LogEventKind::FilterLoaded { id, ok } => {
                self.filter_id = Some(id.clone());
                self.filter_ok = Some(*ok);
            }
            LogEventKind::WindowFocus { focused } => self.focused = *focused,
            LogEventKind::LevelUp { name, class, level } => {
                show_recent = self.level_up(event.ts_ms, name, class, *level);
            }
            LogEventKind::CharacterWhois {
                name,
                class,
                level,
                area,
                ..
            } => {
                show_recent = self.whois(event.ts_ms, name, class, *level, area.as_deref());
            }
            LogEventKind::Death { name } => show_recent = self.death(name),
            LogEventKind::PassiveAllocated { id, .. } => {
                if !self.passives.contains(id) {
                    self.passives.push(id.clone());
                }
            }
            LogEventKind::PassiveUnallocated { id, .. } => {
                self.passives.retain(|known| known != id)
            }
            LogEventKind::RewardReceived { bonus } => self.rewards.push(bonus.clone()),
            LogEventKind::ChatCommandReply {
                command: ChatCommandKind::Deaths,
                value,
            } => {
                if !self.active_is_foreign
                    && let Ok(count) = value.parse::<u32>()
                {
                    self.deaths = count;
                    self.deaths_confirmed = true;
                    self.marker_deaths = Some(count);
                }
            }
            LogEventKind::PointsReceived { .. }
            | LogEventKind::ChatCommandReply { .. }
            | LogEventKind::NpcDialogue { .. } => {}
        }
        if show_recent {
            self.push_recent(&event.ts, recent_kind, recent_text);
        }
    }

    fn start_session(&mut self) {
        self.session_active_ms = 0;
        self.marker_active_ms = 0;
        self.marker_deaths = None;
        self.active_is_foreign = false;
        self.area_active_ms = 0;
        self.load_secs = 0.0;
        self.focused = true;
        self.pending_reset = true;
        self.area_id = None;
        self.area_level = None;
        self.scene_name = None;
    }

    fn enter_area(&mut self, level: u8, area_id: &str) {
        self.area_id = Some(area_id.to_owned());
        self.area_level = Some(level);
        self.scene_name = None;
        self.area_active_ms = 0;
        if area_id == CHARACTER_SELECT_AREA {
            self.pending_reset = true;
            self.marker_active_ms = 0;
            self.marker_deaths = None;
            self.active_is_foreign = false;
        }
        let known = self.visited.iter().any(|seen| seen == area_id);
        if !known && !self.is_safe_or_blank_area(area_id) && area_id != CHARACTER_SELECT_AREA {
            self.visited.push(area_id.to_owned());
        }
    }

    fn level_up(&mut self, ts_ms: i64, name: &str, class: &str, level: u8) -> bool {
        if let Some(pinned) = &self.pinned {
            if name != pinned {
                if !self.identified {
                    self.foreign_seen = true;
                }
                self.active_is_foreign = true;
                return false;
            }
            self.character = Some(pinned.clone());
            if !self.identified && self.foreign_seen {
                self.reset_character_stats();
            }
        } else {
            let known_name = self.character.as_deref() == Some(name);
            let ours = self.character.is_none() || known_name || self.pending_reset;
            if !ours {
                return false;
            }
            if !known_name {
                let switching = self.character.is_some();
                self.character = Some(name.to_owned());
                if switching {
                    self.reset_character_stats();
                }
            }
        }
        self.identified = true;
        self.active_is_foreign = false;
        self.pending_reset = false;
        self.class = Some(class.to_owned());
        let finished = level.saturating_sub(1);
        let elapsed = if self.level_start_certain && self.level == Some(finished) {
            Some(self.level_active_ms)
        } else if level == 2 && self.own_levelups == 0 {
            Some(self.marker_active_ms)
        } else {
            None
        };
        let already_recorded = self
            .records
            .last()
            .is_some_and(|record| record.level == finished);
        if let (Some(active_ms), true, false) = (elapsed, finished >= 1, already_recorded) {
            self.records.push(LevelRecord {
                level: finished,
                active_ms,
                deaths: self.level_deaths,
            });
        }
        if level <= 2 && self.own_levelups == 0 {
            self.deaths_confirmed = true;
        }
        self.level = Some(level.clamp(1, MAX_LEVEL));
        self.level_from_log = true;
        self.level_start_certain = true;
        self.level_active_ms = 0;
        self.level_deaths = 0;
        self.own_levelups += 1;
        self.last_own_levelup_ts = Some(ts_ms);
        true
    }

    fn matches_current_area(&self, area: Option<&str>) -> bool {
        let Some(area) = area else {
            return false;
        };
        let current_area_name = self
            .area_id
            .as_deref()
            .and_then(|id| self.game.area(id))
            .map(|entry| entry.name.as_str());
        [current_area_name, self.scene_name.as_deref()]
            .into_iter()
            .flatten()
            .any(|known| known.eq_ignore_ascii_case(area))
    }

    fn current_area_is_safe(&self) -> bool {
        self.area_id
            .as_deref()
            .is_some_and(|id| self.is_safe_or_blank_area(id))
    }

    fn whois(
        &mut self,
        ts_ms: i64,
        name: &str,
        class: &str,
        level: u8,
        area: Option<&str>,
    ) -> bool {
        if let Some(pinned) = &self.pinned {
            if name != pinned {
                return false;
            }
            self.character = Some(pinned.clone());
            if !self.identified && self.foreign_seen {
                self.reset_character_stats();
            }
        } else {
            let known_name = self.character.as_deref() == Some(name);
            let same_area = self.matches_current_area(area);
            let can_switch = self.pending_reset && same_area && !self.current_area_is_safe();
            let ours = known_name || (self.character.is_none() && same_area) || can_switch;
            if !ours {
                return false;
            }
            if !known_name {
                let switching = self.character.is_some();
                self.character = Some(name.to_owned());
                if switching {
                    self.reset_character_stats();
                }
            }
        }
        let clamped = level.clamp(1, MAX_LEVEL);
        let same_level = self.level == Some(clamped);
        self.identified = true;
        self.active_is_foreign = false;
        self.pending_reset = false;
        self.class = Some(class.to_owned());
        self.level = Some(clamped);
        self.level_from_log = true;
        if !same_level {
            self.level_start_certain = false;
            self.level_active_ms = 0;
        }
        if clamped == 1 {
            self.deaths_confirmed = true;
        }
        self.last_own_levelup_ts = Some(ts_ms);
        true
    }

    fn death(&mut self, name: &str) -> bool {
        let expected = self.pinned.as_deref().or(self.character.as_deref());
        let ours = expected.is_none_or(|own| own == name);
        if ours {
            self.deaths += 1;
            self.level_deaths += 1;
            if let Some(count) = self.marker_deaths.as_mut() {
                *count += 1;
            }
        }
        ours
    }

    fn live_tail_ms(&self, now_ms: i64) -> i64 {
        let gap = now_ms - self.last_ts;
        if self.focused && self.any_event && gap > 0 && gap <= STALE_TAIL_MS {
            gap
        } else {
            0
        }
    }
}

fn rate_from_records(game: &GameData, records: &[LevelRecord]) -> u64 {
    let window: Vec<&LevelRecord> = records
        .iter()
        .rev()
        .filter(|record| record.active_ms > 0)
        .take(RATE_WINDOW_LEVELS)
        .collect();
    let total_xp: u64 = window
        .iter()
        .map(|record| game.xp_to_next(record.level))
        .sum();
    let total_ms: i64 = window.iter().map(|record| record.active_ms).sum();
    if total_ms <= 0 {
        return 0;
    }
    (total_xp as f64 * 3_600_000.0 / total_ms as f64).round() as u64
}

fn manual_override_active(machine: &Machine<'_>, progress: &ProgressState) -> Option<u8> {
    let level = progress.manual_level_override?;
    let active = match progress.manual_level_set_ms {
        Some(set_ms) => machine.last_own_levelup_ts.is_none_or(|ts| ts <= set_ms),
        None => !machine.level_from_log,
    };
    active.then_some(level.clamp(1, MAX_LEVEL))
}

pub fn reduce(
    events: &[LogEvent],
    game: &GameData,
    progress: &ProgressState,
    now_ms: i64,
) -> RunState {
    let mut machine = Machine::new(game, progress.pinned_character.as_deref());
    for event in events {
        machine.apply(event);
    }

    let manual = manual_override_active(&machine, progress);
    let level = manual.or(machine.level);
    let level_source = if manual.is_some() {
        LevelSource::Manual
    } else if machine.level_from_log && machine.level.is_some() {
        LevelSource::Log
    } else {
        LevelSource::Unknown
    };

    let tail_ms = machine.live_tail_ms(now_ms);
    let elapsed_in_level_ms = if manual.is_some() {
        None
    } else if machine.level_start_certain {
        Some(machine.level_active_ms + tail_ms)
    } else {
        None
    };

    let rate = rate_from_records(game, &machine.records);
    let xp_per_hour = (rate > 0).then_some(rate);
    let xp_needed = level.map(|lvl| game.xp_to_next(lvl));
    let projected = match (elapsed_in_level_ms, xp_per_hour, xp_needed) {
        (Some(elapsed), Some(rate), Some(needed)) => {
            let gained = rate as f64 * elapsed as f64 / 3_600_000.0;
            Some((gained.round() as u64).min(needed))
        }
        _ => None,
    };
    let ttl_secs = match (xp_per_hour, xp_needed, projected) {
        (Some(rate), Some(needed), Some(have)) if needed > have => {
            Some((needed - have) * 3600 / rate)
        }
        _ => None,
    };

    let in_town = machine
        .area_id
        .as_deref()
        .is_some_and(|id| game.is_safe_area(id) || id.to_ascii_lowercase().ends_with("_town"));
    let xp_penalty = match (level, machine.area_level, in_town) {
        (Some(lvl), Some(area_level), false) => Some(xp_penalty_pct(lvl, area_level)),
        _ => None,
    };
    let (safe_min, safe_max) = match level {
        Some(lvl) => {
            let (min, max) = safe_band(lvl);
            (Some(min), Some(max))
        }
        None => (None, None),
    };

    let mut level_times: Vec<LevelTime> = machine
        .records
        .iter()
        .map(|record| LevelTime {
            level: record.level,
            secs: (record.active_ms / 1000).max(0) as u64,
            deaths: record.deaths,
            done: true,
        })
        .collect();
    if let (Some(lvl), Some(elapsed)) = (level, elapsed_in_level_ms) {
        level_times.push(LevelTime {
            level: lvl,
            secs: (elapsed / 1000).max(0) as u64,
            deaths: machine.level_deaths,
            done: false,
        });
    }

    let area_name = machine
        .area_id
        .as_deref()
        .and_then(|id| game.area(id).map(|area| area.name.clone()))
        .or_else(|| machine.scene_name.clone());
    let area_part = machine
        .area_id
        .as_deref()
        .and_then(|id| game.part_name_for_area(id))
        .map(str::to_owned);
    let area_art_key = machine
        .area_id
        .as_deref()
        .and_then(|id| game.area_art_key(id))
        .map(str::to_owned);
    let patch = machine
        .patch
        .clone()
        .or_else(|| (!game.patch.is_empty()).then(|| game.patch.clone()));

    RunState {
        has_real_events: machine.any_event,
        patch,
        character_name: machine.character.clone(),
        character_class: machine.class.clone(),
        level,
        level_source,
        area_id: machine.area_id.clone(),
        area_name,
        area_level: machine.area_level,
        area_part,
        area_art_key,
        visited_areas: machine.visited.clone(),
        in_town,
        game_focused: machine.focused,
        xp_per_hour,
        ttl_secs,
        projected_xp_in_level: projected,
        xp_needed_in_level: xp_needed,
        safe_range_min: safe_min,
        safe_range_max: safe_max,
        xp_penalty_pct: xp_penalty,
        session_secs: ((machine.session_active_ms + tail_ms) / 1000).max(0) as u64,
        area_secs: ((machine.area_active_ms + tail_ms) / 1000).max(0) as u64,
        load_secs: machine.load_secs,
        deaths: machine.deaths_confirmed.then_some(machine.deaths),
        level_times,
        build_loaded_name: machine.build_loaded.clone(),
        filter_loaded_id: machine.filter_id.clone(),
        filter_loaded_ok: machine.filter_ok,
        rewards_earned: machine.rewards.clone(),
        allocated_passive_ids: machine.passives.clone(),
        recent_log: machine.recent.iter().cloned().collect(),
    }
}

pub fn build_vetting(events: &[LogEvent], unmatched: &[UnmatchedLine]) -> VettingReport {
    let mut counts: HashMap<&'static str, (u32, Option<String>)> = HashMap::new();
    let mut patch = None;
    for event in events {
        let (key, sample) = signal_of(&event.kind);
        let slot = counts.entry(key).or_insert((0, None));
        slot.0 += 1;
        if sample.is_some() {
            slot.1 = sample;
        }
        if let LogEventKind::PatchVersion { version } = &event.kind {
            patch = Some(version.clone());
        }
    }
    let signals = SIGNAL_TABLE
        .iter()
        .map(|(key, label)| {
            let (count, sample) = counts.remove(key).unwrap_or((0, None));
            VettingSignal {
                key: (*key).to_owned(),
                label: (*label).to_owned(),
                count,
                sample,
            }
        })
        .collect();
    let mut seen = HashSet::new();
    let unmatched_system_lines = unmatched
        .iter()
        .filter(|line| seen.insert(line.text.clone()))
        .take(MAX_REPORT_UNMATCHED)
        .cloned()
        .collect();
    VettingReport {
        patch,
        signals,
        unmatched_system_lines,
    }
}
