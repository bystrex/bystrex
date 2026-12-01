//! Writing project files that are edited both by hand and from the admin.

use std::path::Path;

/// Writes the whole file: first to a temporary file next to it, then renames it, so
/// a server rereading the project never sees half a file.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}
