//! Include areas: `bitrix:main.include`.
//!
//! An area is a Jinja template fragment in `areas/` at the same path as the
//! previous site's file: `/include/phone.php` → `areas/include/phone.html`,
//! `/about/sect_inc.php` → `areas/about/sect_inc.html`. The `bx:main.include` block
//! looks up the file like the Bitrix component: `page` is `<page>_<suffix>` next to
//! the page, `sect` is `sect_<suffix>` in the page folder and, if recursive,
//! up to the root, `file` is the path from `PATH`. A path into the site template folder
//! (`SITE_TEMPLATE_PATH."/include_areas/phone.php"`) leads into that folder itself:
//! `local/templates/<template>/include_areas/phone.html`; if it is not there, the shared
//! `local/templates/.default/` folder, like Bitrix `IncludeFile`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Include areas folder in the project.
pub const AREAS: &str = "areas";
/// The largest area.
pub const MAX_AREA: usize = 1024 * 1024;
const MAX_PATH: usize = 512;
const MAX_DEPTH: usize = 16;
/// Include area folders in the site template folder.
pub const TEMPLATE_AREA_DIRS: &[&str] = &["include_areas", "include", "includes", "inc"];
/// Shared templates folder where Bitrix looks if the site template has no such file.
const SHARED_TEMPLATE: &str = ".default";
/// Area file extensions on the previous site.
const EXTENSIONS: &[&str] = &["php", "html", "htm"];

/// An include area of the previous site.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AreaRecord {
    /// File path from the previous site's root: `/include/phone.php`.
    pub path: String,
    /// Content as is: `{{` and `{%` in it are not executed.
    #[serde(default)]
    pub html: String,
    /// Source PHP instead of `html`: translated by `bystrex migrate template`.
    #[serde(default)]
    pub php: Option<String>,
}

/// A path part that may go into `areas/`: ASCII letters, digits, `_`, `-`, `.`,
/// not hidden and not `..`.
fn segment(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Previous site path → file in `areas/`: `/include/phone.php` → `include/phone.html`.
/// `None` means the path is not allowed (leaving the folder, hidden parts, a foreign extension).
pub fn rel(path: &str) -> Option<String> {
    let trimmed = path.strip_prefix('/').unwrap_or(path);
    if trimmed.is_empty() || trimmed.len() > MAX_PATH {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() > MAX_DEPTH || !parts.iter().all(|p| segment(p)) {
        return None;
    }
    let (last, dirs) = parts.split_last()?;
    let stem = match last.rsplit_once('.') {
        Some((stem, ext)) if EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)) => stem,
        Some(_) => return None,
        None => last,
    };
    if !segment(stem) {
        return None;
    }
    let mut out = dirs.join("/");
    if !out.is_empty() {
        out.push('/');
    }
    out.push_str(stem);
    out.push_str(".html");
    Some(out)
}

/// Where to look for the area (`AREA_FILE_SHOW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Page,
    Sect,
    File,
}

impl Show {
    /// Bitrix parameter value; empty means `page`, as in the component.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "" | "page" => Some(Self::Page),
            "sect" => Some(Self::Sect),
            "file" => Some(Self::File),
            _ => None,
        }
    }
}

/// Area lookup parameters.
#[derive(Debug, Clone)]
pub struct Lookup<'a> {
    pub show: Show,
    /// `AREA_FILE_SUFFIX`, `inc` by default.
    pub suffix: &'a str,
    /// `AREA_FILE_RECURSIVE`: `sect` is also looked up in folders above.
    pub recursive: bool,
    /// `PATH` for `file`: from the root or from the page folder.
    pub path: &'a str,
    /// Page address: `/about/team/`.
    pub current: &'a str,
}

/// The page folder and its file name: `/about/` → (`/about/`, `index`),
/// `/about/team.php` → (`/about/`, `team`).
fn page_parts(current: &str) -> (&str, &str) {
    let at = current.rfind('/').map_or(0, |i| i + 1);
    let (dir, file) = current.split_at(at);
    let dir = if dir.is_empty() { "/" } else { dir };
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    (dir, if stem.is_empty() { "index" } else { stem })
}

/// An area in the site template folder: `/local/templates/main/include_areas/phone.php`
/// → `local/templates/main/include_areas/phone.html`. Component templates and
/// `layout.html` are never areas.
fn in_template(path: &str) -> Option<String> {
    let (template, file) = template_parts(path)?;
    if !crate::sites::check::is_template_name(template) {
        return None;
    }
    let file = rel(file)?;
    if file.starts_with("components/") || file == "layout.html" {
        return None;
    }
    Some(format!("{}/{template}/{file}", crate::layout::TEMPLATES))
}

/// Template and path in its folder: `/local/templates/main/inc/a.php` → (`main`, `inc/a.php`).
fn template_parts(path: &str) -> Option<(&str, &str)> {
    ["/local/templates/", "/bitrix/templates/"]
        .iter()
        .find_map(|p| path.strip_prefix(p))?
        .split_once('/')
}

/// The same file in the shared `.default` folder if the path leads into another template's folder.
fn shared(path: &str) -> Option<String> {
    let (template, file) = template_parts(path)?;
    (template != SHARED_TEMPLATE)
        .then(|| in_template(&format!("/local/templates/{SHARED_TEMPLATE}/{file}")))?
}

/// Previous site area → file from the project root: in `areas/` or in the template folder.
fn target(path: &str) -> Option<String> {
    in_template(path).or_else(|| rel(path).map(|r| format!("{AREAS}/{r}")))
}

/// Candidate files from the project root in lookup order.
pub fn candidates(lookup: &Lookup) -> Vec<String> {
    let (dir, stem) = page_parts(lookup.current);
    let suffix = lookup.suffix;
    let files: Vec<String> = match lookup.show {
        Show::Page => vec![format!("{dir}{stem}_{suffix}.php")],
        Show::Sect => {
            let mut out = vec![format!("{dir}sect_{suffix}.php")];
            if lookup.recursive {
                let mut up = dir.trim_end_matches('/');
                while let Some(at) = up.rfind('/') {
                    up = &up[..at];
                    out.push(format!("{up}/sect_{suffix}.php"));
                }
            }
            out
        }
        Show::File if lookup.path.is_empty() => Vec::new(),
        Show::File if lookup.path.starts_with('/') => vec![lookup.path.to_owned()],
        Show::File => vec![format!("{dir}{}", lookup.path)],
    };
    let mut out: Vec<String> = Vec::new();
    let found = files.iter().flat_map(|f| [target(f), shared(f)]).flatten();
    for rel in found {
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    out
}

/// The first area found in the project `root`: a regular file, and no part
/// of the path is a file system link.
pub fn find(root: &Path, lookup: &Lookup) -> Option<(String, PathBuf)> {
    candidates(lookup)
        .into_iter()
        .find_map(|rel| real_file(root, &rel).map(|path| (rel, path)))
}

/// `root/rel` is a regular file with no links on the path from `root`.
fn real_file(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
    }
    path.is_file().then_some(path)
}

/// An editable area file from the project root: a path from [`find`]
/// (`areas/include/phone.html` or `local/templates/main/include_areas/phone.html`),
/// a regular file, and no folder on the path is a file system link.
pub fn editable(root: &Path, rel: &str) -> Option<PathBuf> {
    let stem = rel.strip_suffix(".html")?;
    let legacy = stem.strip_prefix(&format!("{AREAS}/")).unwrap_or(stem);
    if target(&format!("/{legacy}.php")).as_deref() != Some(rel) {
        return None;
    }
    real_file(root, rel)
}

/// Writes an area from the import; `body` is the PHP translation. An existing file
/// is left alone (`Ok(None)`): someone may have started editing it.
pub fn write(
    root: &Path,
    area: &AreaRecord,
    body: Option<&str>,
) -> Result<Option<PathBuf>, CoreError> {
    let invalid =
        |why: &str| CoreError::Migrate(format!("area {}: {why}", area.path.escape_debug()));
    let rel = rel(&area.path).ok_or_else(|| invalid("invalid path"))?;
    let text = match body {
        Some(body) => body.to_owned(),
        None => crate::scaffold::inert(&area.html),
    };
    if text.len() > MAX_AREA {
        return Err(invalid("larger than 1 MB"));
    }
    let target = root.join(AREAS).join(&rel);
    if std::fs::symlink_metadata(&target).is_ok() {
        return Ok(None);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| invalid(&e.to_string()))?;
    }
    std::fs::write(&target, text).map_err(|e| invalid(&e.to_string()))?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests;
