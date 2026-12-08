use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};
use wayofexile_core::{Workspace, store};

const DEFAULT_WIDTH: u32 = 1420;
const DEFAULT_HEIGHT: u32 = 860;
const MIN_WIDTH: u32 = 960;
const MIN_HEIGHT: u32 = 620;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub monitor_name: Option<String>,
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub monitor_width: u32,
    pub monitor_height: u32,
}

#[derive(Default)]
struct Tracker {
    path: Option<PathBuf>,
    last_normal: Option<WindowGeometry>,
    latest: Option<WindowGeometry>,
    last_saved: Option<WindowGeometry>,
    last_write: Option<Instant>,
}

static TRACKER: Mutex<Tracker> = Mutex::new(Tracker {
    path: None,
    last_normal: None,
    latest: None,
    last_saved: None,
    last_write: None,
});

fn tracker() -> std::sync::MutexGuard<'static, Tracker> {
    TRACKER.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
struct MonitorRect {
    name: Option<String>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl From<&Monitor> for MonitorRect {
    fn from(mon: &Monitor) -> Self {
        let pos = mon.position();
        let size = mon.size();
        Self {
            name: mon.name().cloned(),
            x: pos.x,
            y: pos.y,
            width: size.width.max(1),
            height: size.height.max(1),
        }
    }
}

fn contains_point(mon: &MonitorRect, px: i32, py: i32) -> bool {
    let right = mon
        .x
        .saturating_add(i32::try_from(mon.width).unwrap_or(i32::MAX));
    let bottom = mon
        .y
        .saturating_add(i32::try_from(mon.height).unwrap_or(i32::MAX));
    px >= mon.x && px < right && py >= mon.y && py < bottom
}

fn pick_monitor<'a>(
    saved: &WindowGeometry,
    monitors: &'a [MonitorRect],
) -> Option<&'a MonitorRect> {
    if let Some(ref name) = saved.monitor_name {
        if let Some(exact) = monitors.iter().find(|mon| {
            mon.name.as_deref() == Some(name.as_str())
                && mon.x == saved.monitor_x
                && mon.y == saved.monitor_y
        }) {
            return Some(exact);
        }
        if let Some(by_name) = monitors
            .iter()
            .find(|mon| mon.name.as_deref() == Some(name.as_str()))
        {
            return Some(by_name);
        }
    }
    if let Some(by_origin) = monitors
        .iter()
        .find(|mon| mon.x == saved.monitor_x && mon.y == saved.monitor_y)
    {
        return Some(by_origin);
    }
    let cx = saved
        .x
        .saturating_add(i32::try_from(saved.width / 2).unwrap_or(0));
    let cy = saved
        .y
        .saturating_add(i32::try_from(saved.height / 2).unwrap_or(0));
    monitors
        .iter()
        .find(|mon| contains_point(mon, cx, cy))
        .or_else(|| monitors.first())
}

fn clamp_to_monitor(saved: &WindowGeometry, mon: &MonitorRect) -> (i32, i32, u32, u32) {
    let width = saved
        .width
        .clamp(MIN_WIDTH.min(mon.width), mon.width.max(1));
    let height = saved
        .height
        .clamp(MIN_HEIGHT.min(mon.height), mon.height.max(1));
    let same_origin = saved.monitor_x == mon.x && saved.monitor_y == mon.y;
    let raw_x = if same_origin {
        saved.x
    } else {
        mon.x
            .saturating_add(saved.x.saturating_sub(saved.monitor_x))
    };
    let raw_y = if same_origin {
        saved.y
    } else {
        mon.y
            .saturating_add(saved.y.saturating_sub(saved.monitor_y))
    };
    let max_x = mon
        .x
        .saturating_add(i32::try_from(mon.width.saturating_sub(width)).unwrap_or(0));
    let max_y = mon
        .y
        .saturating_add(i32::try_from(mon.height.saturating_sub(height)).unwrap_or(0));
    let x = raw_x.clamp(mon.x, max_x.max(mon.x));
    let y = raw_y.clamp(mon.y, max_y.max(mon.y));
    (x, y, width, height)
}

pub fn restore(window: &WebviewWindow) {
    let path = window
        .app_handle()
        .state::<Workspace>()
        .paths()
        .window_state();
    let saved = store::read_json_opt::<WindowGeometry>(&path).ok().flatten();
    {
        let mut state = tracker();
        state.path = Some(path);
        if let Some(ref geo) = saved {
            state.last_normal = Some(geo.clone());
            state.latest = Some(geo.clone());
            state.last_saved = Some(geo.clone());
        }
    }
    let Some(saved) = saved else {
        return;
    };
    let monitors: Vec<MonitorRect> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(MonitorRect::from)
        .collect();
    if let Some(mon) = pick_monitor(&saved, &monitors) {
        let (x, y, width, height) = clamp_to_monitor(&saved, mon);
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.set_size(PhysicalSize::new(width, height));
    } else {
        let width = saved.width.max(MIN_WIDTH);
        let height = saved.height.max(MIN_HEIGHT);
        let _ = window.set_position(PhysicalPosition::new(saved.x, saved.y));
        let _ = window.set_size(PhysicalSize::new(width, height));
    }
    if saved.maximized {
        let _ = window.maximize();
    }
}

pub fn record(window: &tauri::Window, flush: bool) {
    if window.is_minimized().unwrap_or(false) {
        if flush {
            flush_now();
        }
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| MonitorRect::from(&m));
    let mut state = tracker();
    let path = state.path.clone().unwrap_or_else(|| {
        window
            .app_handle()
            .state::<Workspace>()
            .paths()
            .window_state()
    });
    state.path = Some(path.clone());

    let geo = if maximized {
        let base = state.last_normal.clone().unwrap_or(WindowGeometry {
            x: monitor.as_ref().map_or(0, |m| m.x),
            y: monitor.as_ref().map_or(0, |m| m.y),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            maximized: true,
            monitor_name: monitor.as_ref().and_then(|m| m.name.clone()),
            monitor_x: monitor.as_ref().map_or(0, |m| m.x),
            monitor_y: monitor.as_ref().map_or(0, |m| m.y),
            monitor_width: monitor.as_ref().map_or(DEFAULT_WIDTH, |m| m.width),
            monitor_height: monitor.as_ref().map_or(DEFAULT_HEIGHT, |m| m.height),
        });
        let (mon_name, mon_x, mon_y, mon_w, mon_h) = match monitor {
            Some(mon) => (mon.name, mon.x, mon.y, mon.width, mon.height),
            None => (
                base.monitor_name.clone(),
                base.monitor_x,
                base.monitor_y,
                base.monitor_width,
                base.monitor_height,
            ),
        };
        WindowGeometry {
            maximized: true,
            monitor_name: mon_name,
            monitor_x: mon_x,
            monitor_y: mon_y,
            monitor_width: mon_w,
            monitor_height: mon_h,
            ..base
        }
    } else {
        let Ok(pos) = window.outer_position() else {
            return;
        };
        let Ok(size) = window.inner_size() else {
            return;
        };
        if size.width < 200 || size.height < 200 {
            return;
        }
        let next = WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized: false,
            monitor_name: monitor.as_ref().and_then(|m| m.name.clone()),
            monitor_x: monitor.as_ref().map_or(0, |m| m.x),
            monitor_y: monitor.as_ref().map_or(0, |m| m.y),
            monitor_width: monitor.as_ref().map_or(size.width, |m| m.width),
            monitor_height: monitor.as_ref().map_or(size.height, |m| m.height),
        };
        state.last_normal = Some(next.clone());
        next
    };

    state.latest = Some(geo.clone());
    let should_write = flush
        || state
            .last_write
            .is_none_or(|prev| prev.elapsed() >= SAVE_DEBOUNCE);
    if should_write && state.last_saved.as_ref() != Some(&geo) {
        let _ = store::write_json(&path, &geo);
        state.last_saved = Some(geo);
        state.last_write = Some(Instant::now());
    }
}

pub fn flush_now() {
    let mut state = tracker();
    let (Some(path), Some(geo)) = (state.path.clone(), state.latest.clone()) else {
        return;
    };
    if state.last_saved.as_ref() != Some(&geo) {
        let _ = store::write_json(&path, &geo);
        state.last_saved = Some(geo);
        state.last_write = Some(Instant::now());
    }
}
