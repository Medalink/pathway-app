use std::borrow::Cow;
use std::path::PathBuf;

use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{Assets, Runtime};

pub struct DiskUi {
    root: PathBuf,
}

impl DiskUi {
    pub fn new() -> Self {
        Self {
            root: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui"),
        }
    }
}

impl<R: Runtime> Assets<R> for DiskUi {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        let relative = key.as_ref().trim_start_matches('/');
        let file = self.root.join(relative).canonicalize().ok()?;
        let root = self.root.canonicalize().ok()?;
        if !file.starts_with(&root) {
            return None;
        }
        std::fs::read(file).ok().map(Cow::Owned)
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}
