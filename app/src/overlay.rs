use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use wayofexile_core::model::OverlayConfig;

use crate::home;
use crate::state::text;

pub const LABEL: &str = "overlay";
const FALLBACK_SIZE: (f64, f64) = (1920.0, 1080.0);

static CREATING: Mutex<()> = Mutex::new(());

fn monitor_bounds(app: &AppHandle) -> (f64, f64, f64, f64) {
    let Ok(Some(monitor)) = app.primary_monitor() else {
        return (0.0, 0.0, FALLBACK_SIZE.0, FALLBACK_SIZE.1);
    };
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    (position.x, position.y, size.width, size.height)
}

fn window(app: &AppHandle) -> Result<WebviewWindow, String> {
    let _creating = CREATING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = app.get_webview_window(LABEL) {
        return Ok(existing);
    }
    let (x, y, width, height) = monitor_bounds(app);
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()))
        .title("Way of Exile Overlay")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focusable(false)
        .focused(false)
        .visible(false)
        .position(x, y)
        .inner_size(width, height);
    if let Some(data) = home::webview_data() {
        builder = builder.data_directory(data);
    }
    let created = builder.build().map_err(text)?;
    created.set_ignore_cursor_events(true).map_err(text)?;
    Ok(created)
}

pub fn should_show(config: &OverlayConfig, game_focused: bool) -> bool {
    config.visible && (config.edit_mode || !config.auto_hide_unfocused || game_focused)
}

pub fn apply(app: &AppHandle, config: &OverlayConfig, game_focused: bool) -> Result<(), String> {
    if !should_show(config, game_focused) {
        if let Some(existing) = app.get_webview_window(LABEL) {
            let _ = existing.set_focusable(false);
            existing.hide().map_err(text)?;
        }
        return Ok(());
    }
    let overlay = window(app)?;
    overlay
        .set_ignore_cursor_events(!config.edit_mode)
        .map_err(text)?;
    overlay.set_focusable(config.edit_mode).map_err(text)?;
    overlay.show().map_err(text)?;
    if config.edit_mode {
        overlay.set_focus().map_err(text)?;
    }
    Ok(())
}

pub fn close(app: &AppHandle) {
    if let Some(existing) = app.get_webview_window(LABEL) {
        let _ = existing.destroy();
    }
}
