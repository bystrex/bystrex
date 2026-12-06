//! File checks made while rendering (a component template folder, its
//! `style.css` and `script.js`), kept for a second: a page with several
//! blocks would otherwise ask the file system on every request.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, UNIX_EPOCH};

/// The modification time (seconds) and size of a regular file.
pub(crate) type Stamp = (u64, u64);

static STAMPS: LazyLock<moka::sync::Cache<(PathBuf, bool), Option<Stamp>>> = LazyLock::new(|| {
    moka::sync::Cache::builder()
        .max_capacity(10_000)
        .time_to_live(Duration::from_secs(1))
        .build()
});

/// The stamp of `path` if it is a regular file. `follow` follows a symbolic
/// link; without it a link is not a file.
pub(crate) fn stamp(path: &Path, follow: bool) -> Option<Stamp> {
    let key = (path.to_path_buf(), follow);
    STAMPS.get_with(key, || read(path, follow))
}

fn read(path: &Path, follow: bool) -> Option<Stamp> {
    let meta = if follow {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    }
    .ok()?;
    if !meta.is_file() {
        return None;
    }
    let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((time.as_secs(), meta.len()))
}

/// Forgets every stamp: the site files were reloaded.
pub(crate) fn clear() {
    STAMPS.invalidate_all();
}
