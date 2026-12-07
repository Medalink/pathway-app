use std::ffi::OsString;
use std::path::PathBuf;

const HOME_ENV: &str = "WAYOFEXILE_HOME";

pub fn dir() -> Option<PathBuf> {
    std::env::var_os(HOME_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub fn is_isolated() -> bool {
    dir().is_some()
}

pub fn webview_data() -> Option<PathBuf> {
    let data = dir()?.join("webview2");
    let _ = std::fs::create_dir_all(&data);
    Some(data)
}

pub fn from_args() {
    if is_isolated() {
        return;
    }
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let home = if arg == "--home" {
            args.next()
        } else {
            arg.to_str()
                .and_then(|text| text.strip_prefix("--home="))
                .map(OsString::from)
        };
        if let Some(home) = home.filter(|home| !home.is_empty()) {
            // SAFETY: called first in main, before any thread exists.
            unsafe { std::env::set_var(HOME_ENV, home) };
            return;
        }
    }
}

pub fn redirect_temp() {
    let Some(home) = dir() else {
        return;
    };
    let temp = home.join("temp");
    let _ = std::fs::create_dir_all(&temp);
    // SAFETY: called in main before any thread exists.
    unsafe {
        std::env::set_var("TMP", &temp);
        std::env::set_var("TEMP", &temp);
    }
}
