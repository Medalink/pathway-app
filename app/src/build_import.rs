use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use reqwest::Client;
use reqwest::redirect::Policy;
use serde::Serialize;
use tauri::{AppHandle, Manager};
use wayofexile_core::import::{
    self, ImportSource, MOBALYTICS_BLOCKED_MSG, MaxrollGuide, MaxrollProfileInfo,
};
use wayofexile_core::model::{AppSnapshot, BuildSummary};
use wayofexile_core::{Workspace, builds, store};

use crate::art;
use crate::state::{publish, text};

const MAXROLL_ENV: &str = "WAYOFEXILE_MAXROLL_BASE";
const MAXROLL_PLANNER_ENV: &str = "WAYOFEXILE_MAXROLL_PLANNER_BASE";
const POBBIN_ENV: &str = "WAYOFEXILE_POBBIN_BASE";
const POENINJA_ENV: &str = "WAYOFEXILE_POENINJA_BASE";
const MAXROLL_DEFAULT: &str = "https://maxroll.gg";
const MAXROLL_PLANNER_DEFAULT: &str = "https://planners.maxroll.gg";
const POBBIN_DEFAULT: &str = "https://pobb.in";
const POENINJA_DEFAULT: &str = "https://poe.ninja";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const LIVE_SNAPSHOT_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const MAX_REDIRECTS: usize = 3;
const MAX_HTML_BYTES: usize = 6 * 1024 * 1024;
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const MAX_POB_RAW_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ImportBuildResult {
    Imported {
        build: BuildSummary,
        snapshot: Box<AppSnapshot>,
    },
    ChooseProfile {
        title: String,
        author: String,
        source_url: Option<String>,
        profiles: Vec<MaxrollProfileInfo>,
    },
}

fn is_loopback(url: &str) -> bool {
    let Some(authority) = url
        .strip_prefix("http://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
    else {
        return false;
    };
    if authority.contains('@') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    matches!(host, "127.0.0.1" | "localhost")
        && port.is_none_or(|value| !value.is_empty() && value.chars().all(|ch| ch.is_ascii_digit()))
}

fn base_from(var: &str, default: &str) -> String {
    std::env::var(var)
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| is_loopback(value))
        .unwrap_or_else(|| default.to_owned())
}

fn build_client() -> Option<Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Client::builder()
        .user_agent(format!(
            "WayOfExile/{} (+https://wayofexile.com)",
            wayofexile_core::VERSION
        ))
        .connect_timeout(REQUEST_TIMEOUT)
        .redirect(Policy::none())
        .build()
        .ok()
}

fn client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    CLIENT.get_or_init(build_client).as_ref()
}

fn resolve_same_origin_redirect(origin: &str, location: &str) -> Option<String> {
    let trimmed = location.trim();
    if trimmed.starts_with('/') && !trimmed.starts_with("//") {
        return Some(format!("{origin}{trimmed}"));
    }
    let prefix = format!("{origin}/");
    trimmed.starts_with(&prefix).then(|| trimmed.to_owned())
}

async fn fetch_text(origin: &str, path: &str, cap: usize) -> Result<String, String> {
    let client = client().ok_or_else(|| "Could not initialize HTTP client.".to_owned())?;
    let mut url = format!("{origin}{path}");
    for _ in 0..=MAX_REDIRECTS {
        let mut response = client
            .get(&url)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|err| format!("Network request failed: {err}"))?;
        let status = response.status();
        if status.is_redirection() {
            let Some(location) = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
            else {
                return Err(format!(
                    "Redirect from {origin} was missing a Location header."
                ));
            };
            url = resolve_same_origin_redirect(origin, location)
                .ok_or_else(|| "Refused cross-origin redirect while importing build.".to_owned())?;
            continue;
        }
        if status.as_u16() == 403 {
            return Err(
                "That site blocked the download (HTTP 403). Export a PoB2 share code or .build file and paste it here."
                    .to_owned(),
            );
        }
        if status.as_u16() == 404 {
            return Err("Build not found at that URL (HTTP 404).".to_owned());
        }
        if status.as_u16() == 429 {
            return Err("Rate limited by that site. Wait a moment and try again.".to_owned());
        }
        if !status.is_success() {
            return Err(format!(
                "Build download failed with HTTP {}.",
                status.as_u16()
            ));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| format!("Reading response failed: {err}"))?
        {
            if body.len().saturating_add(chunk.len()) > cap {
                return Err("Build download exceeded size limit.".to_owned());
            }
            body.extend_from_slice(&chunk);
        }
        return String::from_utf8(body)
            .map_err(|_| "Downloaded build response was not valid UTF-8.".to_owned());
    }
    Err("Too many redirects while importing build.".to_owned())
}

fn cache_fresh_for(path: &Path, ttl: Duration) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age <= ttl)
}

fn cache_fresh(path: &Path) -> bool {
    cache_fresh_for(path, CACHE_TTL)
}

fn poeninja_character_key(
    league: &str,
    account: &str,
    name: &str,
    time_machine: Option<&str>,
) -> String {
    format!(
        "poeninja:{}|{}|{}|{}",
        import::percent_encode_query(league),
        import::percent_encode_query(account),
        import::percent_encode_query(name),
        time_machine
            .map(import::percent_encode_query)
            .unwrap_or_else(|| "*".to_owned()),
    )
}

fn cache_dir(workspace: &Workspace) -> PathBuf {
    workspace.paths().builds_dir().join("cache")
}

fn prune_cache(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        if path.is_file() && !cache_fresh(&path) {
            let _ = fs::remove_file(path);
        }
    }
}

async fn load_maxroll_guide(
    workspace: &Workspace,
    slug: &str,
    source_url: &str,
) -> Result<MaxrollGuide, String> {
    let dir = cache_dir(workspace);
    let cache_path = dir.join(format!("maxroll-guide-{slug}.json"));
    if cache_fresh(&cache_path)
        && let Ok(Some(cached)) = store::read_json_opt::<MaxrollGuide>(&cache_path)
    {
        return Ok(cached);
    }
    let base = base_from(MAXROLL_ENV, MAXROLL_DEFAULT);
    let html = fetch_text(&base, &format!("/poe2/build-guides/{slug}"), MAX_HTML_BYTES).await?;
    let guide = import::extract_maxroll_from_html(&html, Some(source_url)).map_err(text)?;
    let _ = store::write_json(&cache_path, &guide);
    prune_cache(&dir);
    Ok(guide)
}

async fn load_maxroll_planner(
    workspace: &Workspace,
    id: &str,
    source_url: &str,
) -> Result<MaxrollGuide, String> {
    let dir = cache_dir(workspace);
    let cache_path = dir.join(format!("maxroll-planner-{id}.json"));
    if cache_fresh(&cache_path)
        && let Ok(Some(cached)) = store::read_json_opt::<MaxrollGuide>(&cache_path)
    {
        return Ok(cached);
    }
    let base = base_from(MAXROLL_PLANNER_ENV, MAXROLL_PLANNER_DEFAULT);
    let raw = fetch_text(&base, &format!("/profiles/poe2/{id}"), MAX_JSON_BYTES).await?;
    let guide = import::parse_maxroll_planner_json(&raw, Some(source_url)).map_err(text)?;
    let _ = store::write_json(&cache_path, &guide);
    prune_cache(&dir);
    Ok(guide)
}

async fn load_pobbin_xml(workspace: &Workspace, id: &str) -> Result<String, String> {
    let dir = cache_dir(workspace);
    let cache_path = dir.join(format!("pobbin-{}.xml", builds::short_hash(id)));
    if cache_fresh(&cache_path)
        && let Ok(cached) = fs::read_to_string(&cache_path)
        && !cached.trim().is_empty()
    {
        return Ok(cached);
    }
    let base = base_from(POBBIN_ENV, POBBIN_DEFAULT);
    let raw = fetch_text(&base, &format!("/{id}/raw"), MAX_POB_RAW_BYTES).await?;
    let xml = import::decode_pob_code(&raw).map_err(text)?;
    let _ = store::write_atomic(&cache_path, xml.as_bytes());
    prune_cache(&dir);
    Ok(xml)
}

async fn load_poeninja_character_xml(
    workspace: &Workspace,
    league: &str,
    account: &str,
    name: &str,
    time_machine: Option<&str>,
) -> Result<String, String> {
    let dir = cache_dir(workspace);
    let cache_key = poeninja_character_key(league, account, name, time_machine);
    let cache_path = dir.join(format!(
        "poeninja-char-{}.xml",
        builds::short_hash(&cache_key)
    ));
    let ttl = if time_machine.is_some() {
        CACHE_TTL
    } else {
        LIVE_SNAPSHOT_CACHE_TTL
    };
    if cache_fresh_for(&cache_path, ttl)
        && let Ok(cached) = fs::read_to_string(&cache_path)
        && !cached.trim().is_empty()
    {
        return Ok(cached);
    }
    let base = base_from(POENINJA_ENV, POENINJA_DEFAULT);
    let snap_path = format!(
        "/poe2/api/data/snapshot-versions?league={}",
        import::percent_encode_query(league)
    );
    let snap_json = fetch_text(&base, &snap_path, MAX_JSON_BYTES).await?;
    let overview = import::parse_poeninja_snapshot_name(&snap_json, league).map_err(text)?;
    let mut raw_path = format!(
        "/poe2/pob/raw/overview/code?account={}&name={}&overview={}",
        import::percent_encode_query(account),
        import::percent_encode_query(name),
        import::percent_encode_query(&overview),
    );
    if let Some(tm) = time_machine {
        raw_path.push_str("&timeMachine=");
        raw_path.push_str(&import::percent_encode_query(tm));
    }
    let raw = fetch_text(&base, &raw_path, MAX_POB_RAW_BYTES).await?;
    let xml = import::decode_pob_code(&raw).map_err(text)?;
    let _ = store::write_atomic(&cache_path, xml.as_bytes());
    prune_cache(&dir);
    Ok(xml)
}

async fn load_poeninja_pob_xml(workspace: &Workspace, id: &str) -> Result<String, String> {
    let dir = cache_dir(workspace);
    let cache_path = dir.join(format!("poeninja-pob-{}.xml", builds::short_hash(id)));
    if cache_fresh(&cache_path)
        && let Ok(cached) = fs::read_to_string(&cache_path)
        && !cached.trim().is_empty()
    {
        return Ok(cached);
    }
    let base = base_from(POENINJA_ENV, POENINJA_DEFAULT);
    let raw = fetch_text(&base, &format!("/poe2/pob/raw/{id}"), MAX_POB_RAW_BYTES).await?;
    let xml = import::decode_pob_code(&raw).map_err(text)?;
    let _ = store::write_atomic(&cache_path, xml.as_bytes());
    prune_cache(&dir);
    Ok(xml)
}

fn finish_maxroll(
    app: &AppHandle,
    guide: &MaxrollGuide,
    name: Option<&str>,
    profile_index: Option<usize>,
) -> Result<ImportBuildResult, String> {
    let workspace = app.state::<Workspace>();
    let profiles = import::list_maxroll_profiles(workspace.game(), guide);
    if profile_index.is_none() && profiles.len() > 1 {
        return Ok(ImportBuildResult::ChooseProfile {
            title: guide.title.clone(),
            author: guide.author.clone(),
            source_url: guide.source_url.clone(),
            profiles,
        });
    }
    let index = profile_index.unwrap_or(0);
    let mut selected = import::select_maxroll_profile(guide, index).map_err(text)?;
    if let Some(custom) = name.map(str::trim).filter(|value| !value.is_empty()) {
        selected.name = custom.to_owned();
    }
    let build = workspace.import_maxroll_build(&selected).map_err(text)?;
    art::trigger();
    let snapshot = publish(app)?;
    Ok(ImportBuildResult::Imported {
        build,
        snapshot: Box::new(snapshot),
    })
}

fn finish_imported(app: &AppHandle, build: BuildSummary) -> Result<ImportBuildResult, String> {
    art::trigger();
    let snapshot = publish(app)?;
    Ok(ImportBuildResult::Imported {
        build,
        snapshot: Box::new(snapshot),
    })
}

pub async fn run(
    app: &AppHandle,
    source: String,
    name: Option<String>,
    profile_index: Option<usize>,
) -> Result<ImportBuildResult, String> {
    let workspace = app.state::<Workspace>();
    match import::classify_source(&source).map_err(text)? {
        ImportSource::MaxrollGuideUrl { slug, url } => {
            let guide = load_maxroll_guide(&workspace, &slug, &url).await?;
            finish_maxroll(app, &guide, name.as_deref(), profile_index)
        }
        ImportSource::MaxrollPlannerUrl { id, url } => {
            let guide = load_maxroll_planner(&workspace, &id, &url).await?;
            finish_maxroll(app, &guide, name.as_deref(), profile_index)
        }
        ImportSource::PobbinUrl { id, .. } => {
            let xml = load_pobbin_xml(&workspace, &id).await?;
            let key = format!("pobbin:{id}");
            let build = workspace
                .import_pob_xml(&xml, name.as_deref(), Some(&key))
                .map_err(text)?;
            finish_imported(app, build)
        }
        ImportSource::PoeNinjaCharacterUrl {
            league,
            account,
            name: char_name,
            time_machine,
            ..
        } => {
            let xml = load_poeninja_character_xml(
                &workspace,
                &league,
                &account,
                &char_name,
                time_machine.as_deref(),
            )
            .await?;
            let key =
                poeninja_character_key(&league, &account, &char_name, time_machine.as_deref());
            let default_title = format!(
                "{char_name} - {}",
                import::derive_pob_name(&xml, "poe.ninja")
            );
            let display_name = name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(&default_title);
            let build = workspace
                .import_pob_xml(&xml, Some(display_name), Some(&key))
                .map_err(text)?;
            finish_imported(app, build)
        }
        ImportSource::PoeNinjaPobUrl { id, .. } => {
            let xml = load_poeninja_pob_xml(&workspace, &id).await?;
            let key = format!("poeninja-pob:{id}");
            let build = workspace
                .import_pob_xml(&xml, name.as_deref(), Some(&key))
                .map_err(text)?;
            finish_imported(app, build)
        }
        ImportSource::InlinePobXml(xml) => {
            let build = workspace
                .import_pob_xml(&xml, name.as_deref(), None)
                .map_err(text)?;
            finish_imported(app, build)
        }
        ImportSource::InlinePobCode(code) => {
            let build = workspace
                .import_pob_code(&code, name.as_deref(), None)
                .map_err(text)?;
            finish_imported(app, build)
        }
        ImportSource::InlineJson(json) => {
            if let Ok(guide) = import::parse_maxroll_planner_json(&json, None) {
                finish_maxroll(app, &guide, name.as_deref(), profile_index)
            } else {
                let build = workspace
                    .import_planner_json(&json, name.as_deref())
                    .map_err(text)?;
                finish_imported(app, build)
            }
        }
        ImportSource::MobalyticsBlocked => Err(MOBALYTICS_BLOCKED_MSG.to_owned()),
        ImportSource::UnsupportedUrl { host } => Err(format!(
            "Direct URL import is not supported for {host}. Use a Maxroll, poe.ninja, or pobb.in PoE2 URL, a PoB2 share code, or .build JSON."
        )),
    }
}
