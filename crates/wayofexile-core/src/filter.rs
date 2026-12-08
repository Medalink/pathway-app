use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::error::{Error, Result};
use crate::game_data::GameData;
use crate::model::{
    ActiveBuild, FilterBaseOutcome, FilterFit, FilterStrictness, LootFilterBaseCheck,
    LootFilterFile, LootFilterReport, StepKind,
};
use crate::store;

const MAX_FILTER_BYTES: u64 = 4 * 1024 * 1024;
const ONLINE_FILTERS_DIR: &str = "OnlineFilters";
const GENERATED_FILTER_NAME: &str = "wayofexile-level-sync.filter";
const BASE_HEADER_PREFIX: &str = "wayofexile-base:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuleAction {
    Show,
    Hide,
    Minimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone)]
struct NumCond {
    op: CmpOp,
    value: u32,
}

impl NumCond {
    fn matches(&self, actual: u32) -> bool {
        match self.op {
            CmpOp::Eq => actual == self.value,
            CmpOp::Lt => actual < self.value,
            CmpOp::Le => actual <= self.value,
            CmpOp::Gt => actual > self.value,
            CmpOp::Ge => actual >= self.value,
        }
    }
}

#[derive(Debug, Clone)]
enum RarityCond {
    Cmp(NumCond),
    Set(Vec<u32>),
}

impl RarityCond {
    fn matches(&self, actual: u32) -> bool {
        match self {
            Self::Cmp(cond) => cond.matches(actual),
            Self::Set(values) => values.contains(&actual),
        }
    }
}

#[derive(Debug, Clone)]
struct StringMatcher {
    exact: bool,
    values: Vec<String>,
}

impl StringMatcher {
    fn matches(&self, actual: &str) -> bool {
        let actual_lower = actual.to_ascii_lowercase();
        self.values.iter().any(|needle| {
            if self.exact {
                actual_lower == *needle
            } else {
                actual_lower.contains(needle)
            }
        })
    }
}

#[derive(Debug, Clone)]
struct FilterRule {
    line: u32,
    action: RuleAction,
    class: Option<StringMatcher>,
    base_type: Option<StringMatcher>,
    rarity: Option<RarityCond>,
    area_level: Vec<NumCond>,
    item_level: Vec<NumCond>,
    has_continue: bool,
    highlighted: bool,
    has_unmodeled_narrow_cond: bool,
}

#[derive(Debug, Clone)]
struct ParsedFilter {
    path: PathBuf,
    embedded_base_id: Option<String>,
    info: LootFilterFile,
    rules: Vec<FilterRule>,
}

#[derive(Default)]
pub struct FilterCache {
    docs_dir: Option<PathBuf>,
    entries: HashMap<PathBuf, ((u64, i64), ParsedFilter)>,
}

impl FilterCache {
    pub fn invalidate(&mut self) {
        self.entries.clear();
    }

    fn scan(&mut self, docs_dir: &Path, active_hints: &[&str]) -> Vec<ParsedFilter> {
        if self.docs_dir.as_deref() != Some(docs_dir) {
            self.docs_dir = Some(docs_dir.to_path_buf());
            self.entries.clear();
        }
        let hint_keys: Vec<String> = active_hints
            .iter()
            .map(|hint| normalize_filter_key(hint))
            .filter(|key| !key.is_empty())
            .collect();
        let mut live_paths = HashSet::new();
        let mut found = Vec::new();

        if let Ok(entries) = fs::read_dir(docs_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !entry.file_type().is_ok_and(|t| !t.is_dir()) {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !name.to_ascii_lowercase().ends_with(".filter") {
                    continue;
                }
                let Some(stamp) = file_stamp(&path) else {
                    continue;
                };
                live_paths.insert(path.clone());
                let id = name
                    .strip_suffix(".filter")
                    .or_else(|| name.strip_suffix(".FILTER"))
                    .unwrap_or(&name)
                    .to_owned();
                if let Some((cached_stamp, cached)) = self.entries.get(&path)
                    && *cached_stamp == stamp
                {
                    let mut cloned = cached.clone();
                    cloned.info.is_active = false;
                    found.push(cloned);
                    continue;
                }
                let Some(text) = read_capped_text(&path) else {
                    continue;
                };
                let parsed = parse_filter_text(path.clone(), id, name, false, false, &text);
                self.entries.insert(path, (stamp, parsed.clone()));
                found.push(parsed);
            }
        }

        let online_dir = docs_dir.join(ONLINE_FILTERS_DIR);
        if let Ok(entries) = fs::read_dir(&online_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !entry.file_type().is_ok_and(|t| !t.is_dir()) {
                    continue;
                }
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                let Some(stamp) = file_stamp(&path) else {
                    continue;
                };
                live_paths.insert(path.clone());
                if let Some((cached_stamp, cached)) = self.entries.get(&path)
                    && *cached_stamp == stamp
                {
                    let mut cloned = cached.clone();
                    cloned.info.is_active = false;
                    found.push(cloned);
                    continue;
                }
                let Some(text) = read_capped_text(&path) else {
                    continue;
                };
                if !text.starts_with("#Online Item Filter") && !text.contains("\nShow") {
                    continue;
                }
                let parsed = parse_filter_text(
                    path.clone(),
                    name.clone(),
                    format!("{ONLINE_FILTERS_DIR}/{name}"),
                    true,
                    false,
                    &text,
                );
                self.entries.insert(path, (stamp, parsed.clone()));
                found.push(parsed);
            }
        }

        for want in &hint_keys {
            if let Some(matched) = found
                .iter_mut()
                .find(|item| normalize_filter_key(&item.info.id) == *want)
            {
                matched.info.is_active = true;
                break;
            }
        }

        self.entries.retain(|path, _| live_paths.contains(path));
        found.sort_by(|left, right| {
            right
                .info
                .is_active
                .cmp(&left.info.is_active)
                .then_with(|| {
                    left.info
                        .display_name
                        .to_ascii_lowercase()
                        .cmp(&right.info.display_name.to_ascii_lowercase())
                })
        });
        found
    }
}

fn file_stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILTER_BYTES {
        return None;
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0);
    Some((meta.len(), modified))
}

fn sanitize_comment_text(raw: &str) -> String {
    raw.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn parse_cmp_op(token: &str) -> Option<(CmpOp, Option<&str>)> {
    if let Some(rest) = token.strip_prefix(">=") {
        Some((CmpOp::Ge, (!rest.is_empty()).then_some(rest)))
    } else if let Some(rest) = token.strip_prefix("<=") {
        Some((CmpOp::Le, (!rest.is_empty()).then_some(rest)))
    } else if let Some(rest) = token.strip_prefix("==") {
        Some((CmpOp::Eq, (!rest.is_empty()).then_some(rest)))
    } else if let Some(rest) = token.strip_prefix('>') {
        Some((CmpOp::Gt, (!rest.is_empty()).then_some(rest)))
    } else if let Some(rest) = token.strip_prefix('<') {
        Some((CmpOp::Lt, (!rest.is_empty()).then_some(rest)))
    } else if let Some(rest) = token.strip_prefix('=') {
        Some((CmpOp::Eq, (!rest.is_empty()).then_some(rest)))
    } else {
        None
    }
}

fn parse_num_cond(rest: &str) -> Option<NumCond> {
    let mut parts = rest.split_whitespace();
    let first = parts.next()?;
    let cond = if let Some((op, inline)) = parse_cmp_op(first) {
        let num_str = inline.or_else(|| parts.next())?;
        let value = num_str.parse::<u32>().ok()?;
        NumCond { op, value }
    } else {
        let value = first.parse::<u32>().ok()?;
        NumCond {
            op: CmpOp::Eq,
            value,
        }
    };
    if parts.next().is_some() {
        return None;
    }
    Some(cond)
}

fn rarity_rank(token: &str) -> Option<u32> {
    match token.trim().to_ascii_lowercase().as_str() {
        "normal" => Some(0),
        "magic" => Some(1),
        "rare" => Some(2),
        "unique" => Some(3),
        _ => None,
    }
}

fn parse_rarity_cond(rest: &str) -> Option<RarityCond> {
    let mut parts = rest.split_whitespace();
    let first = parts.next()?;
    if let Some((op, inline)) = parse_cmp_op(first) {
        let val_str = inline.or_else(|| parts.next())?;
        let value = rarity_rank(val_str)?;
        if parts.next().is_some() {
            return None;
        }
        return Some(RarityCond::Cmp(NumCond { op, value }));
    }
    let mut values = Vec::new();
    values.push(rarity_rank(first)?);
    for token in parts {
        values.push(rarity_rank(token)?);
    }
    Some(RarityCond::Set(values))
}

fn parse_string_matcher(rest: &str) -> Option<StringMatcher> {
    let mut slice = rest.trim();
    let exact = if let Some(after) = slice.strip_prefix("==") {
        slice = after.trim_start();
        true
    } else {
        false
    };
    let mut values = Vec::new();
    let bytes = slice.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        if bytes[idx] == b'"' {
            idx += 1;
            let start = idx;
            while idx < bytes.len() && bytes[idx] != b'"' {
                idx += 1;
            }
            let val = slice[start..idx].trim();
            if !val.is_empty() {
                values.push(val.to_ascii_lowercase());
            }
            if idx < bytes.len() {
                idx += 1;
            }
        } else {
            let start = idx;
            while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
                idx += 1;
            }
            let val = slice[start..idx].trim();
            if !val.is_empty() {
                values.push(val.to_ascii_lowercase());
            }
        }
    }
    (!values.is_empty()).then_some(StringMatcher { exact, values })
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_quote = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quote = !in_quote,
            '#' if !in_quote => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn detect_strictness(text: &str) -> (FilterStrictness, &'static str) {
    let lower = text.to_ascii_lowercase();
    if lower.contains("uber") {
        (FilterStrictness::UberStrict, "Uber Strict")
    } else if lower.contains("very-strict")
        || lower.contains("very strict")
        || lower.contains("verystrict")
    {
        (FilterStrictness::VeryStrict, "Very Strict")
    } else if lower.contains("semi-strict")
        || lower.contains("semi strict")
        || lower.contains("semistrict")
    {
        (FilterStrictness::SemiStrict, "Semi-Strict")
    } else if lower.contains("strict") {
        (FilterStrictness::Strict, "Strict")
    } else if lower.contains("regular")
        || lower.contains("soft")
        || lower.contains("leveling")
        || lower.contains("campaign")
    {
        (FilterStrictness::Regular, "Regular")
    } else {
        (FilterStrictness::Custom, "Custom")
    }
}

fn is_style_keyword(keyword: &str) -> bool {
    matches!(
        keyword,
        "SetFontSize"
            | "SetTextColor"
            | "SetBorderColor"
            | "SetBackgroundColor"
            | "PlayAlertSound"
            | "PlayAlertSoundPositional"
            | "CustomAlertSound"
            | "CustomAlertSoundOptional"
            | "MinimapIcon"
            | "PlayEffect"
            | "DisableDropSound"
            | "EnableDropSound"
            | "DisableDropSoundIfAlertSound"
            | "EnableDropSoundIfAlertSound"
            | "Continue"
    )
}

fn parse_filter_text(
    path: PathBuf,
    id: String,
    file_name: String,
    is_online: bool,
    is_active: bool,
    text: &str,
) -> ParsedFilter {
    let mut display_name = id.clone();
    let mut author: Option<String> = None;
    let mut version: Option<String> = None;
    let mut last_updated: Option<String> = None;
    let mut strict_hint = String::new();
    let mut embedded_base_id: Option<String> = None;

    for line in text.lines().take(40) {
        let trimmed = line.trim();
        let Some(comment) = trimmed.strip_prefix('#') else {
            if !trimmed.is_empty() {
                break;
            }
            continue;
        };
        let body = comment.trim();
        if let Some(val) = body.strip_prefix(BASE_HEADER_PREFIX) {
            let v = val.trim();
            if !v.is_empty() {
                embedded_base_id = Some(v.to_owned());
            }
        } else if let Some(val) = body.strip_prefix("name:") {
            let v = val.trim();
            if !v.is_empty() {
                display_name = v.to_owned();
            }
        } else if let Some(val) = body.strip_prefix("filterVersion:") {
            let v = val.trim();
            if !v.is_empty() {
                version = Some(v.to_owned());
            }
        } else if let Some(val) = body.strip_prefix("lastUpdate:") {
            let v = val.trim();
            if !v.is_empty() {
                last_updated = Some(v.to_owned());
            }
        } else if let Some(val) = body.strip_prefix("VERSION:") {
            let v = val.trim();
            if !v.is_empty() {
                version = Some(v.to_owned());
            }
        } else if let Some(val) = body.strip_prefix("AUTHOR:") {
            let v = val.trim();
            if !v.is_empty() {
                author = Some(v.to_owned());
            }
        } else if let Some(val) = body.strip_prefix("TYPE:") {
            let v = val.trim();
            if !v.is_empty() {
                strict_hint = v.to_owned();
            }
        }
    }

    let (strictness, strictness_label) = if !strict_hint.is_empty() {
        detect_strictness(&strict_hint)
    } else {
        detect_strictness(&display_name)
    };

    let mut rules: Vec<FilterRule> = Vec::new();
    let mut current: Option<FilterRule> = None;
    let mut show_count = 0_u32;
    let mut hide_count = 0_u32;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let clean = strip_inline_comment(raw_line).trim();
        if clean.is_empty() {
            continue;
        }
        let first_word = clean.split_whitespace().next().unwrap_or_default();
        if let Some(action) = match first_word {
            "Show" => Some(RuleAction::Show),
            "Hide" => Some(RuleAction::Hide),
            "Minimal" => Some(RuleAction::Minimal),
            _ => None,
        } {
            if let Some(done) = current.take() {
                rules.push(done);
            }
            match action {
                RuleAction::Show | RuleAction::Minimal => show_count += 1,
                RuleAction::Hide => hide_count += 1,
            }
            current = Some(FilterRule {
                line: line_no,
                action,
                class: None,
                base_type: None,
                rarity: None,
                area_level: Vec::new(),
                item_level: Vec::new(),
                has_continue: false,
                highlighted: false,
                has_unmodeled_narrow_cond: false,
            });
            continue;
        }
        let Some(rule) = current.as_mut() else {
            continue;
        };
        let rest = clean[first_word.len()..].trim();
        match first_word {
            "Class" => match parse_string_matcher(rest) {
                Some(matcher) => rule.class = Some(matcher),
                None => rule.has_unmodeled_narrow_cond = true,
            },
            "BaseType" => match parse_string_matcher(rest) {
                Some(matcher) => rule.base_type = Some(matcher),
                None => rule.has_unmodeled_narrow_cond = true,
            },
            "Rarity" => match parse_rarity_cond(rest) {
                Some(cond) => rule.rarity = Some(cond),
                None => rule.has_unmodeled_narrow_cond = true,
            },
            "AreaLevel" => match parse_num_cond(rest) {
                Some(cond) => rule.area_level.push(cond),
                None => rule.has_unmodeled_narrow_cond = true,
            },
            "ItemLevel" => match parse_num_cond(rest) {
                Some(cond) => rule.item_level.push(cond),
                None => rule.has_unmodeled_narrow_cond = true,
            },
            "Continue" => rule.has_continue = true,
            "PlayAlertSound"
            | "PlayAlertSoundPositional"
            | "CustomAlertSound"
            | "CustomAlertSoundOptional"
            | "MinimapIcon"
            | "PlayEffect" => {
                rule.highlighted = true;
            }
            "SetFontSize" => {
                if rest.parse::<u32>().is_ok_and(|size| size >= 36) {
                    rule.highlighted = true;
                }
            }
            other if is_style_keyword(other) => {}
            _ => {
                rule.has_unmodeled_narrow_cond = true;
            }
        }
    }
    if let Some(done) = current.take() {
        rules.push(done);
    }

    let info = LootFilterFile {
        id,
        file_name,
        display_name,
        is_online,
        is_active,
        author,
        version,
        last_updated,
        strictness,
        strictness_label: strictness_label.to_owned(),
        rule_count: rules.len() as u32,
        show_count,
        hide_count,
    };
    ParsedFilter {
        path,
        embedded_base_id,
        info,
        rules,
    }
}

fn read_capped_text(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILTER_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn normalize_filter_key(raw: &str) -> String {
    raw.trim()
        .strip_suffix(".filter")
        .or_else(|| raw.trim().strip_suffix(".FILTER"))
        .unwrap_or(raw.trim())
        .to_ascii_lowercase()
}

fn outcome_for_action(action: RuleAction, highlighted: bool) -> FilterBaseOutcome {
    match action {
        RuleAction::Hide => FilterBaseOutcome::Hidden,
        RuleAction::Show | RuleAction::Minimal => {
            if highlighted {
                FilterBaseOutcome::Highlighted
            } else {
                FilterBaseOutcome::Shown
            }
        }
    }
}

fn evaluate_base(
    rules: &[FilterRule],
    base: &str,
    item_class: &str,
    area_level: u32,
    rarity: u32,
) -> (FilterBaseOutcome, Option<u32>) {
    let mut highlighted = false;
    let mut last_continue: Option<(RuleAction, u32)> = None;
    for rule in rules {
        if rule.has_unmodeled_narrow_cond {
            continue;
        }
        if let Some(matcher) = &rule.class
            && !matcher.matches(item_class)
        {
            continue;
        }
        if let Some(matcher) = &rule.base_type
            && !matcher.matches(base)
        {
            continue;
        }
        if let Some(cond) = &rule.rarity
            && !cond.matches(rarity)
        {
            continue;
        }
        if rule.area_level.iter().any(|cond| !cond.matches(area_level)) {
            continue;
        }
        if rule.item_level.iter().any(|cond| !cond.matches(area_level)) {
            continue;
        }
        if rule.highlighted {
            highlighted = true;
        }
        if rule.has_continue {
            last_continue = Some((rule.action, rule.line));
            continue;
        }
        return (
            outcome_for_action(rule.action, highlighted),
            Some(rule.line),
        );
    }
    if let Some((action, line)) = last_continue {
        return (outcome_for_action(action, highlighted), Some(line));
    }
    (FilterBaseOutcome::Shown, None)
}

fn recommended_for_level(level: u8) -> (&'static str, FilterStrictness, FilterStrictness) {
    if level < 30 {
        (
            "Regular (campaign)",
            FilterStrictness::Regular,
            FilterStrictness::Regular,
        )
    } else if level < 65 {
        (
            "Regular or Semi-Strict (acts 3-4)",
            FilterStrictness::Regular,
            FilterStrictness::SemiStrict,
        )
    } else if level < 80 {
        (
            "Semi-Strict or Strict (early Waystones)",
            FilterStrictness::SemiStrict,
            FilterStrictness::Strict,
        )
    } else {
        (
            "Strict or Very Strict (high Waystones)",
            FilterStrictness::Strict,
            FilterStrictness::VeryStrict,
        )
    }
}

fn strictness_rank(strictness: FilterStrictness) -> Option<u8> {
    match strictness {
        FilterStrictness::Regular => Some(1),
        FilterStrictness::SemiStrict => Some(2),
        FilterStrictness::Strict => Some(3),
        FilterStrictness::VeryStrict => Some(4),
        FilterStrictness::UberStrict => Some(5),
        FilterStrictness::Custom => None,
    }
}

fn strictness_fit(
    actual: FilterStrictness,
    min_rec: FilterStrictness,
    max_rec: FilterStrictness,
) -> FilterFit {
    let (Some(a), Some(lo), Some(hi)) = (
        strictness_rank(actual),
        strictness_rank(min_rec),
        strictness_rank(max_rec),
    ) else {
        return FilterFit::Unknown;
    };
    if a < lo {
        FilterFit::TooLoose
    } else if a > hi {
        FilterFit::TooStrict
    } else {
        FilterFit::Aligned
    }
}

fn extract_build_bases(
    game: &GameData,
    build: &ActiveBuild,
    level: u8,
) -> Vec<(String, String, String, u8)> {
    let max_level = level.saturating_add(16).min(100);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for step in &build.steps {
        if step.kind != StepKind::Item {
            continue;
        }
        if step.level > max_level && out.len() >= 8 {
            continue;
        }
        let base_candidate = if step.sub.eq_ignore_ascii_case("Unique") {
            continue;
        } else if !step.sub.trim().is_empty() && game.base_items.contains_key(step.sub.trim()) {
            step.sub.trim()
        } else if game.base_items.contains_key(step.title.trim()) {
            step.title.trim()
        } else {
            continue;
        };
        let Some(base_info) = game.base_items.get(base_candidate) else {
            continue;
        };
        let item_class = base_info.item_class.clone();
        if !seen.insert(base_candidate.to_ascii_lowercase()) {
            continue;
        }
        out.push((
            step.label.clone(),
            base_candidate.to_owned(),
            item_class,
            step.level,
        ));
        if out.len() >= 14 {
            break;
        }
    }
    out
}

fn quote_filter_list(values: &[String]) -> String {
    values
        .iter()
        .map(|val| format!("\"{}\"", sanitize_comment_text(val).replace('"', "")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_level_sync_block(
    level: u8,
    area_level: u8,
    build: Option<&ActiveBuild>,
    checks: &[LootFilterBaseCheck],
    embedded_base_id: Option<&str>,
) -> String {
    let raw_title = build
        .map(|b| b.name.as_str())
        .unwrap_or("Current Character");
    let title = sanitize_comment_text(raw_title);
    let ceiling = area_level.max(level).saturating_add(12).min(82);
    let mut lines = vec![
        format!("# Way of Exile level-sync override (Lv {level}, {title})"),
        "# Paste at the top of your PoE2 .filter file or save via Write level filter.".to_owned(),
    ];
    if let Some(base_id) = embedded_base_id {
        lines.push(format!(
            "# {BASE_HEADER_PREFIX} {}",
            sanitize_comment_text(base_id)
        ));
    }
    lines.push(String::new());

    let needed_bases: Vec<String> = checks
        .iter()
        .filter(|check| !check.base.is_empty())
        .map(|check| check.base.clone())
        .collect();
    if !needed_bases.is_empty() {
        lines.push(format!(
            "# Highlight active build bases through area level {ceiling}"
        ));
        lines.push("Show".to_owned());
        lines.push(format!("    AreaLevel <= {ceiling}"));
        lines.push("    Rarity >= Normal".to_owned());
        lines.push(format!(
            "    BaseType == {}",
            quote_filter_list(&needed_bases)
        ));
        lines.push("    SetFontSize 40".to_owned());
        lines.push("    SetTextColor 0 212 255 255".to_owned());
        lines.push("    SetBorderColor 0 212 255 255".to_owned());
        lines.push("    SetBackgroundColor 12 24 30 245".to_owned());
        lines.push("    MinimapIcon 1 Cyan Star".to_owned());
        lines.push("    PlayEffect Cyan".to_owned());
        lines.push("    PlayAlertSound 2 220".to_owned());
        lines.push(String::new());
    }

    if level < 65 {
        lines.push("# Always highlight Magic+ boots and uncut gems during campaign".to_owned());
        lines.push("Show".to_owned());
        lines.push(format!("    AreaLevel <= {}", ceiling.min(68)));
        lines.push("    Class \"Boots\"".to_owned());
        lines.push("    Rarity >= Magic".to_owned());
        lines.push("    SetFontSize 38".to_owned());
        lines.push("    SetBorderColor 107 228 255 255".to_owned());
        lines.push(String::new());
        lines.push("Show".to_owned());
        lines.push(format!("    AreaLevel <= {}", ceiling.min(68)));
        lines.push(
            "    BaseType == \"Uncut Skill Gem\" \"Uncut Support Gem\" \"Uncut Spirit Gem\""
                .to_owned(),
        );
        lines.push("    SetFontSize 42".to_owned());
        lines.push("    SetBorderColor 0 212 255 255".to_owned());
        lines.push("    MinimapIcon 0 Cyan Diamond".to_owned());
    } else {
        let min_tier = level.saturating_sub(64).clamp(1, 15);
        lines.push(format!(
            "# Highlight Waystones for Lv {level} endgame progression"
        ));
        lines.push("Show".to_owned());
        lines.push("    Class \"Waystones\"".to_owned());
        lines.push(format!("    WaystoneTier >= {min_tier}"));
        lines.push("    SetFontSize 42".to_owned());
        lines.push("    SetBorderColor 0 212 255 255".to_owned());
        lines.push("    MinimapIcon 0 Cyan Square".to_owned());
    }
    lines.push("    PlayEffect Cyan".to_owned());
    lines.push(String::new());

    lines.join("\n")
}

fn build_report(
    game: &GameData,
    parsed: Vec<ParsedFilter>,
    level: u8,
    area_level: u8,
    active_build: Option<&ActiveBuild>,
) -> LootFilterReport {
    let effective_level = level.max(1);
    let effective_area = if area_level > 0 {
        area_level
    } else {
        effective_level
    };
    let (rec_label, min_rec, max_rec) = recommended_for_level(effective_level);

    let active_parsed = parsed.iter().find(|item| item.info.is_active);
    let installed_count = parsed.len();

    let build_bases = active_build
        .map(|build| extract_build_bases(game, build, effective_level))
        .unwrap_or_default();

    let mut base_checks = Vec::new();
    let mut hidden_count = 0_u32;
    for (slot, base, item_class, step_level) in build_bases {
        let (outcome, rule_line) = match active_parsed {
            Some(filter) => evaluate_base(
                &filter.rules,
                &base,
                &item_class,
                u32::from(effective_area),
                2,
            ),
            None => (FilterBaseOutcome::Shown, None),
        };
        if outcome == FilterBaseOutcome::Hidden {
            hidden_count += 1;
        }
        base_checks.push(LootFilterBaseCheck {
            slot,
            base,
            item_class,
            level: step_level,
            outcome,
            rule_line,
        });
    }

    let fit = active_parsed.map(|f| strictness_fit(f.info.strictness, min_rec, max_rec));
    let advice = match (active_parsed, fit) {
        (None, _) if installed_count == 0 => format!(
            "No local or online filter found in Documents/My Games/Path of Exile 2. Recommended at Lv {effective_level}: {rec_label}."
        ),
        (None, _) => format!(
            "{installed_count} {} installed, but none is active in Path of Exile 2 yet. Recommended at Lv {effective_level}: {rec_label}.",
            if installed_count == 1 {
                "filter"
            } else {
                "filters"
            }
        ),
        (Some(f), Some(FilterFit::TooStrict)) => format!(
            "{} ({}) is stricter than recommended for Lv {effective_level} ({rec_label}); leveling bases may be hidden.",
            f.info.display_name, f.info.strictness_label
        ),
        (Some(f), Some(FilterFit::TooLoose)) => format!(
            "{} ({}) is looser than recommended for Lv {effective_level} ({rec_label}); consider stepping up strictness.",
            f.info.display_name, f.info.strictness_label
        ),
        (Some(f), Some(FilterFit::Aligned)) if hidden_count > 0 => format!(
            "{} matches Lv {effective_level}, but hides {hidden_count} active build {}. Use the level-sync override below.",
            f.info.display_name,
            if hidden_count == 1 { "base" } else { "bases" }
        ),
        (Some(f), Some(FilterFit::Aligned)) => format!(
            "{} ({}) matches Lv {effective_level} well ({} {} parsed).",
            f.info.display_name,
            f.info.strictness_label,
            f.info.rule_count,
            if f.info.rule_count == 1 {
                "rule"
            } else {
                "rules"
            }
        ),
        (Some(f), _) => format!(
            "Loaded {} ({} {}). Recommended strictness at Lv {effective_level}: {rec_label}.",
            f.info.display_name,
            f.info.rule_count,
            if f.info.rule_count == 1 {
                "rule"
            } else {
                "rules"
            }
        ),
    };

    let level_sync_block = build_level_sync_block(
        effective_level,
        effective_area,
        active_build,
        &base_checks,
        None,
    );

    LootFilterReport {
        active_filter: active_parsed.map(|item| item.info.clone()),
        installed: parsed.into_iter().map(|item| item.info).collect(),
        current_level: effective_level,
        area_level: effective_area,
        recommended_strictness: rec_label.to_owned(),
        strictness_fit: fit,
        advice,
        base_checks,
        hidden_count,
        level_sync_block,
    }
}

pub fn analyze_cached(
    cache: &mut FilterCache,
    game: &GameData,
    docs_dir: Option<&Path>,
    active_hints: &[&str],
    level: u8,
    area_level: u8,
    active_build: Option<&ActiveBuild>,
) -> LootFilterReport {
    let parsed = docs_dir
        .map(|dir| cache.scan(dir, active_hints))
        .unwrap_or_default();
    build_report(game, parsed, level, area_level, active_build)
}

#[allow(
    clippy::too_many_arguments,
    reason = "filter writer receives cache, game data, paths, level context, and mode"
)]
pub fn write_level_filter_cached(
    cache: &mut FilterCache,
    game: &GameData,
    docs_dir: &Path,
    active_hints: &[&str],
    level: u8,
    area_level: u8,
    active_build: Option<&ActiveBuild>,
    include_active_base: bool,
) -> Result<(PathBuf, LootFilterReport)> {
    if !docs_dir.is_dir() {
        return Err(Error::message(
            "Set your Path of Exile 2 Documents folder in Settings before writing a filter.",
        ));
    }
    let parsed = cache.scan(docs_dir, active_hints);
    let effective_level = level.max(1);
    let effective_area = if area_level > 0 {
        area_level
    } else {
        effective_level
    };

    let base_filter = if include_active_base {
        match parsed.iter().find(|item| item.info.is_active) {
            Some(active) if active.info.file_name == GENERATED_FILTER_NAME => {
                let wanted = active.embedded_base_id.as_deref().ok_or_else(|| {
                    Error::message(
                        "wayofexile-level-sync.filter is currently active without a recorded base filter. Uncheck 'Include active filter' or switch back to your base filter first.",
                    )
                })?;
                let wanted_key = normalize_filter_key(wanted);
                let found = parsed
                    .iter()
                    .find(|item| {
                        item.info.file_name != GENERATED_FILTER_NAME
                            && normalize_filter_key(&item.info.id) == wanted_key
                    })
                    .ok_or_else(|| {
                        Error::message(format!(
                            "Base filter '{wanted}' previously embedded in wayofexile-level-sync.filter was not found."
                        ))
                    })?;
                Some(found.clone())
            }
            Some(active) => Some(active.clone()),
            None => None,
        }
    } else {
        None
    };

    let report_before = build_report(game, parsed, effective_level, effective_area, active_build);
    let mut content = build_level_sync_block(
        effective_level,
        effective_area,
        active_build,
        &report_before.base_checks,
        base_filter.as_ref().map(|item| item.info.id.as_str()),
    );

    if let Some(base) = base_filter
        && let Some(raw_text) = read_capped_text(&base.path)
    {
        content.push_str("\n# --- Base filter: ");
        content.push_str(&sanitize_comment_text(&base.info.display_name));
        content.push_str(" ---\n");
        for line in raw_text.lines() {
            if line.starts_with("#Online Item Filter") {
                continue;
            }
            content.push_str(line);
            content.push('\n');
        }
    }

    let out_path = docs_dir.join(GENERATED_FILTER_NAME);
    store::write_atomic(&out_path, content.as_bytes())?;
    let refreshed = cache.scan(docs_dir, active_hints);
    let report = build_report(
        game,
        refreshed,
        effective_level,
        effective_area,
        active_build,
    );
    Ok((out_path, report))
}
