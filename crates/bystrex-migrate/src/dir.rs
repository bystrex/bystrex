//! Component template folder → Bystrex template folder: `template.php` →
//! `template.html`, `lang/<language>/template.php` → `lang/<language>.toml`, styles,
//! scripts and images as is. Other PHP is not migrated; a note is left about it.
//! File system links are not followed; size and depth are limited.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::emit::Note;

/// The largest file that is migrated.
const MAX_FILE: u64 = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0}: the file already exists (repeat with overwrite)")]
    Exists(PathBuf),
    #[error(
        "{0}: no template.php or complex component pages — this is not a component template folder"
    )]
    NotTemplate(PathBuf),
    #[error("{0}: no header.php — this is not a site template folder")]
    NotSiteTemplate(PathBuf),
}

/// What was done: written files and notes on the source files.
#[derive(Debug, Default)]
pub struct Report {
    pub written: Vec<PathBuf>,
    pub notes: Vec<(String, Note)>,
    /// Files that were already in the folder and were left as is.
    pub kept: Vec<PathBuf>,
}

impl Report {
    pub(crate) fn note(&mut self, file: &str, line: usize, text: impl Into<String>) {
        let text = text.into();
        self.notes.push((file.to_owned(), Note { line, text }));
    }

    /// Leftover `MIGRATE:` marks for `MIGRATION.md`.
    pub fn markdown(&self, title: &str) -> String {
        let mut out = format!("## {title}\n\n");
        if self.notes.is_empty() {
            out.push_str("Migrated without manual edits.\n");
        }
        for (file, note) in &self.notes {
            let text = note.text.replace('`', "'");
            out.push_str(&format!("- `{file}:{}` — {text}\n", note.line));
        }
        for path in &self.kept {
            let path = path.display().to_string().replace('`', "'");
            out.push_str(&format!(
                "- `{path}` — was already in the project and edited, left as is: \
                 compare it with the old site by hand\n"
            ));
        }
        out
    }
}

pub(crate) struct Job<'a> {
    pub(crate) src: &'a Path,
    pub(crate) dst: &'a Path,
    pub(crate) overwrite: bool,
    pub(crate) report: Report,
    /// A site template folder rather than a component one (`crate::site_template`).
    pub(crate) site: Option<crate::site_template::Site>,
    /// No overwriting: which existing files may be replaced (path from the
    /// destination folder). `None` means an existing file is an error.
    pub(crate) replace: Option<&'a dyn Fn(&Path) -> bool>,
    /// A complex component template: pages instead of `template.php`.
    pub(crate) complex: bool,
    /// Phrases per destination file (`lang/<language>.toml`), written at the end.
    pub(crate) langs: BTreeMap<PathBuf, toml::Table>,
}

pub(crate) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ConvertError + '_ {
    move |e| ConvertError::Io(path.to_owned(), e)
}

impl Job<'_> {
    pub(crate) fn write(&mut self, rel: &Path, bytes: &[u8]) -> Result<(), ConvertError> {
        let path = self.dst.join(rel);
        if !self.overwrite && path.exists() {
            match self.replace {
                Some(replace) if replace(rel) => {}
                Some(_) => {
                    self.report.kept.push(rel.to_owned());
                    return Ok(());
                }
                None => return Err(ConvertError::Exists(path)),
            }
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        fs::write(&path, bytes).map_err(io(&path))?;
        self.report.written.push(path);
        Ok(())
    }

    pub(crate) fn read_text(
        &mut self,
        path: &Path,
        rel: &str,
    ) -> Result<Option<String>, ConvertError> {
        let bytes = fs::read(path).map_err(io(path))?;
        let bytes = bytes
            .strip_prefix(b"\xEF\xBB\xBF")
            .unwrap_or(&bytes)
            .to_vec();
        match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(text)),
            Err(_) => {
                self.report.note(
                    rel,
                    0,
                    "the file is not UTF-8: convert it and repeat the migration",
                );
                Ok(None)
            }
        }
    }

    fn file(&mut self, path: &Path, rel: &Path) -> Result<(), ConvertError> {
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        let parts: Vec<&str> = rel_s.split('/').collect();
        if self.site.is_some() && self.site_file(path, &parts, &rel_s)? {
            return Ok(());
        }
        self.template_file(path, &parts, &rel_s, Path::new(""))
    }

    pub(crate) fn walk(&mut self, rel: &Path, depth: usize) -> Result<(), ConvertError> {
        let dir = self.src.join(rel);
        let mut entries: Vec<_> = fs::read_dir(&dir)
            .map_err(io(&dir))?
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let rel = rel.join(entry.file_name());
            let shown = rel.to_string_lossy().into_owned();
            let meta = fs::symlink_metadata(entry.path()).map_err(io(&entry.path()))?;
            if meta.file_type().is_symlink() {
                self.report.note(&shown, 0, "file system link skipped");
            } else if meta.is_dir() {
                // Component templates inside a site template are migrated separately.
                if self.site.is_some() && rel == Path::new("components") {
                    continue;
                }
                if depth >= MAX_DEPTH {
                    self.report.note(&shown, 0, "nesting too deep, skipped");
                } else {
                    self.walk(&rel, depth + 1)?;
                }
            } else if meta.len() > MAX_FILE {
                self.report
                    .note(&shown, 0, "file larger than 16 MB, skipped");
            } else if meta.is_file() {
                self.file(&entry.path(), &rel)?;
            }
        }
        Ok(())
    }
}

/// Migrates the component template folder `src` to `dst`; a complex component
/// template comes with its pages and nested templates (`crate::component_files`).
pub fn convert_dir(src: &Path, dst: &Path, overwrite: bool) -> Result<Report, ConvertError> {
    let complex = crate::component_files::is_complex(src);
    if !complex && !src.join("template.php").is_file() {
        return Err(ConvertError::NotTemplate(src.to_owned()));
    }
    let mut job = Job {
        src,
        dst,
        overwrite,
        report: Report::default(),
        site: None,
        replace: None,
        complex,
        langs: BTreeMap::new(),
    };
    job.walk(Path::new(""), 0)?;
    job.write_langs()?;
    Ok(job.report)
}
