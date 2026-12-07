use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleet_updater::{FeedLayout, Track, UpdaterConfig};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::Update;
use wayofexile_core::Workspace;
use wayofexile_core::model::{SettingsPatch, UpdaterStatus};

use crate::state::{self, text};

const BASE_ENV: &str = "WAYOFEXILE_UPDATE_BASE";
const FEED_BASE: &str = "https://github.com/Medalink/wayofexile-app/releases";
const BETA_CHANNEL: &str = "beta-channel";
const FIRST_CHECK: Duration = Duration::from_secs(15);
const RECHECK: Duration = Duration::from_secs(15 * 60);
const NOTES_DROP_PREFIXES: &[&str] = &[
    "Install:",
    "Commit:",
    "App commit:",
    "Beta of ",
    "Built from the same commit",
    "Promoted from ",
];

struct Shared {
    update: Option<Update>,
    feed_version: Option<String>,
    notes: String,
    error: Option<String>,
    checking: bool,
    installing: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    update: None,
    feed_version: None,
    notes: String::new(),
    error: None,
    checking: false,
    installing: false,
});

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn config() -> UpdaterConfig {
    UpdaterConfig {
        base_env: BASE_ENV,
        feed_base: FEED_BASE.to_owned(),
        layout: FeedLayout::GithubReleases {
            beta_channel: BETA_CHANNEL.to_owned(),
        },
        notes_drop_prefixes: NOTES_DROP_PREFIXES,
    }
}

fn track(app: &AppHandle) -> Track {
    let saved = app
        .state::<Workspace>()
        .load_settings()
        .ok()
        .and_then(|settings| settings.track);
    Track::resolve(saved.as_deref(), &fleet_updater::version(app))
}

pub fn status(app: &AppHandle) -> UpdaterStatus {
    let version = fleet_updater::version(app);
    let track = track(app);
    let shared = shared();
    UpdaterStatus {
        is_dev: fleet_updater::is_dev(&version),
        version: version.to_string(),
        track: track.key().to_owned(),
        checking: shared.checking,
        installing: shared.installing,
        offer_version: shared.update.as_ref().map(|update| update.version.clone()),
        offer_notes: if shared.update.is_some() {
            shared.notes.clone()
        } else {
            String::new()
        },
        latest_feed_version: shared.feed_version.clone(),
        error: shared.error.clone(),
    }
}

fn announce(app: &AppHandle) {
    let _ = app.emit("wayofexile:updater", status(app));
}

pub async fn refresh(app: &AppHandle) {
    loop {
        let started = track(app);
        {
            let mut shared = shared();
            if shared.checking || shared.installing {
                return;
            }
            shared.checking = true;
        }
        announce(app);
        let result =
            fleet_updater::check(app, &config(), started, &fleet_updater::version(app)).await;
        let stale = track(app) != started;
        {
            let mut shared = shared();
            shared.checking = false;
            if !stale {
                match result {
                    Ok(found) => {
                        shared.update = found.update;
                        shared.feed_version = found.version.map(|version| version.to_string());
                        shared.notes = found.notes;
                        shared.error = None;
                    }
                    Err(err) => shared.error = Some(err),
                }
            }
        }
        announce(app);
        if !stale {
            return;
        }
    }
}

pub async fn set_track(app: &AppHandle, track: Track) -> Result<UpdaterStatus, String> {
    let patch = SettingsPatch {
        track: Some(Some(track.key().to_owned())),
        ..SettingsPatch::default()
    };
    app.state::<Workspace>()
        .update_settings(patch)
        .map_err(text)?;
    {
        let mut shared = shared();
        shared.update = None;
        shared.feed_version = None;
        shared.notes.clear();
        shared.error = None;
    }
    refresh(app).await;
    let _ = state::publish(app);
    Ok(status(app))
}

pub async fn install(app: &AppHandle) -> Result<(), String> {
    let update = {
        let mut shared = shared();
        if shared.installing {
            return Err("An update is already installing.".to_owned());
        }
        let Some(update) = shared.update.clone() else {
            return Err("There is no update to install.".to_owned());
        };
        shared.installing = true;
        update
    };
    announce(app);
    let result = update.download_and_install(|_, _| {}, || {}).await;
    shared().installing = false;
    announce(app);
    result.map_err(|err| format!("The update was not installed: {err}"))
}

pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            if fleet_updater::enabled(&fleet_updater::version(&app), BASE_ENV) {
                tauri::async_runtime::block_on(refresh(&app));
            }
            std::thread::sleep(RECHECK);
        }
    });
}
