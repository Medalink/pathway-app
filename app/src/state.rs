use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};

use tauri::{AppHandle, Emitter, Manager};
use wayofexile_core::Workspace;
use wayofexile_core::model::AppSnapshot;

use crate::{clipboard, updater, watch};

static TOWN_STATE: AtomicU8 = AtomicU8::new(0);

pub fn text(err: impl Display) -> String {
    err.to_string()
}

fn note_town_transition(app: &AppHandle, snapshot: &AppSnapshot, allow_copy: bool) {
    let next = if snapshot.run.in_town { 2 } else { 1 };
    let prev = TOWN_STATE.swap(next, Ordering::AcqRel);
    if allow_copy
        && prev == 1
        && next == 2
        && snapshot.overlay.auto_copy_vendor_in_town
        && let Some(regex) = snapshot
            .active_build
            .as_ref()
            .and_then(|build| build.vendor_regexes.first())
    {
        let _ = clipboard::write_text(Some(app), &regex.pattern);
    }
}

pub fn snapshot(app: &AppHandle) -> Result<AppSnapshot, String> {
    let mut snapshot = app.state::<Workspace>().load_snapshot().map_err(text)?;
    snapshot.updater = updater::status(app);
    snapshot.health.watching = snapshot.health.watching && watch::is_active();
    let _ = TOWN_STATE.compare_exchange(
        0,
        if snapshot.run.in_town { 2 } else { 1 },
        Ordering::AcqRel,
        Ordering::Acquire,
    );
    Ok(snapshot)
}

pub fn publish(app: &AppHandle) -> Result<AppSnapshot, String> {
    let snapshot = snapshot(app)?;
    note_town_transition(app, &snapshot, true);
    let _ = app.emit("wayofexile:state", &snapshot);
    Ok(snapshot)
}
