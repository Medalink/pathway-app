use std::fmt::Display;

use tauri::{AppHandle, Emitter, Manager};
use wayofexile_core::Workspace;
use wayofexile_core::model::AppSnapshot;

use crate::{updater, watch};

pub fn text(err: impl Display) -> String {
    err.to_string()
}

pub fn snapshot(app: &AppHandle) -> Result<AppSnapshot, String> {
    let mut snapshot = app.state::<Workspace>().load_snapshot().map_err(text)?;
    snapshot.updater = updater::status(app);
    snapshot.health.watching = snapshot.health.watching && watch::is_active();
    Ok(snapshot)
}

pub fn publish(app: &AppHandle) -> Result<AppSnapshot, String> {
    let snapshot = snapshot(app)?;
    let _ = app.emit("wayofexile:state", &snapshot);
    Ok(snapshot)
}
