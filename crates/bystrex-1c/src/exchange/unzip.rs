//! Unpacking a 1C archive with protection against zip bombs and path escapes (zip-slip).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use crate::Error;

/// Limits for unpacking one archive.
#[derive(Debug, Clone, Copy)]
pub struct UnzipLimits {
    /// How many entries an archive may have.
    pub max_entries: usize,
    /// How many bytes may be written to disk in total: counted by real
    /// unpacked bytes, not by archive headers.
    pub max_total: u64,
}

impl Default for UnzipLimits {
    fn default() -> Self {
        Self {
            max_entries: 100_000,
            max_total: 4 << 30,
        }
    }
}

fn bad(why: impl Into<String>) -> Error {
    Error::Value(why.into())
}

/// Unpacks `archive` into `dest`. Every entry name goes through the same check
/// as a file name in `mode=file`; directories, symlinks and entries with bad names
/// reject the whole archive. Returns the names of unpacked files.
pub fn unzip(archive: &Path, dest: &Path, limits: UnzipLimits) -> Result<Vec<String>, Error> {
    let mut zip =
        zip::ZipArchive::new(File::open(archive)?).map_err(|e| bad(format!("archive: {e}")))?;
    if zip.len() > limits.max_entries {
        return Err(Error::Limit(format!(
            "archive has more than {} files",
            limits.max_entries
        )));
    }
    let mut left = limits.max_total;
    let mut names = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad(format!("archive: {e}")))?;
        let raw = entry
            .name()
            .map_err(|e| bad(format!("archive: {e}")))?
            .into_owned();
        if entry.is_dir() {
            continue;
        }
        if entry.is_symlink() {
            return Err(bad(format!("archive: link {raw}")));
        }
        // An absolute path in an archive is a sign of forgery: reject it instead of stripping.
        let absolute = raw.starts_with(['/', '\\']);
        let Some(name) = super::filename(&raw)
            .filter(|_| !absolute)
            .filter(|n| !n.to_ascii_lowercase().ends_with(".zip"))
        else {
            return Err(bad(format!("archive: invalid name \"{raw}\"")));
        };
        let path = dest.join(&name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = File::create(&path)?;
        // Read one byte more than what is left: the overflow shows without trusting the header.
        let written = io::copy(&mut (&mut entry).take(left + 1), &mut out)?;
        out.flush()?;
        if written > left {
            drop(out);
            let _ = fs::remove_file(&path);
            return Err(Error::Limit(format!(
                "unpacked archive is larger than {} bytes",
                limits.max_total
            )));
        }
        left -= written;
        names.push(name);
    }
    Ok(names)
}
