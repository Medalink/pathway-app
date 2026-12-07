#[cfg(windows)]
mod imp {
    use std::time::Duration;

    use tauri::{AppHandle, Manager};
    use wayofexile_core::Workspace;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    use crate::{commands, home};

    const CF_UNICODETEXT: u32 = 13;
    const POLL: Duration = Duration::from_millis(400);
    const OPEN_RETRY: Duration = Duration::from_millis(15);
    const OPEN_TRIES: u32 = 5;
    const MAX_BYTES: usize = 256 * 1024;
    const ITEM_PREFIX: &str = "Item Class:";

    fn read_open_clipboard() -> Option<String> {
        // SAFETY: the caller holds the clipboard open, and the returned handle stays owned by the clipboard.
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` is the global memory block the open clipboard returned.
        let bytes = unsafe { GlobalSize(handle) };
        if bytes == 0 || bytes > MAX_BYTES {
            return None;
        }
        // SAFETY: `handle` is a movable global memory block, locked here and unlocked below.
        let locked = unsafe { GlobalLock(handle) }.cast::<u16>().cast_const();
        if locked.is_null() {
            return None;
        }
        // SAFETY: the lock keeps `bytes` readable bytes at `locked` until GlobalUnlock, and the block is u16-aligned text.
        let units = unsafe { std::slice::from_raw_parts(locked, bytes / 2) };
        let end = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        // SAFETY: `handle` was locked above by this thread.
        unsafe { GlobalUnlock(handle) };
        Some(text)
    }

    pub fn read_text() -> Option<String> {
        for _ in 0..OPEN_TRIES {
            // SAFETY: a null owner window is allowed and ties the clipboard to the calling thread.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                let text = read_open_clipboard();
                // SAFETY: this thread opened the clipboard just above.
                unsafe { CloseClipboard() };
                return text;
            }
            std::thread::sleep(OPEN_RETRY);
        }
        None
    }

    fn grading_enabled(app: &AppHandle) -> bool {
        app.state::<Workspace>()
            .load_settings()
            .is_ok_and(|settings| settings.clipboard_grade)
    }

    pub fn start(app: AppHandle) {
        if home::is_isolated() {
            return;
        }
        std::thread::spawn(move || {
            // SAFETY: GetClipboardSequenceNumber has no preconditions.
            let mut last = unsafe { GetClipboardSequenceNumber() };
            loop {
                std::thread::sleep(POLL);
                // SAFETY: GetClipboardSequenceNumber has no preconditions.
                let now = unsafe { GetClipboardSequenceNumber() };
                if now == last {
                    continue;
                }
                last = now;
                if !grading_enabled(&app) {
                    continue;
                }
                if let Some(text) =
                    read_text().filter(|text| text.trim_start().starts_with(ITEM_PREFIX))
                {
                    let _ = commands::grade_and_publish(&app, &text);
                }
            }
        });
    }
}

#[cfg(windows)]
pub use imp::{read_text, start};

#[cfg(not(windows))]
pub fn read_text() -> Option<String> {
    None
}

#[cfg(not(windows))]
pub fn start(_app: tauri::AppHandle) {}
