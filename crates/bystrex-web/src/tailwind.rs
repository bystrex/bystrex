//! Tailwind on the server: CSS for the classes that occur in the project.
//!
//! When the site loads (in `bystrex dev`, on every reload) the core
//! reads the HTML and Markdown of the template, pages, components and modules and builds
//! the `<template>/tailwind.css` file from the classes found. The browser needs no
//! JavaScript compiler, and the page does not flash without styles. The theme (colors,
//! fonts, breakpoints) is set by an optional `tailwind.toml` next to the template.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use bystrex_core::layout;
use bystrex_core::sites::check::is_template_name;
use bystrex_core::Project;

use crate::state::AppState;

/// The name of the built file in the template folder.
pub const FILE: &str = "tailwind.css";
/// Theme settings in the template folder.
pub const CONFIG: &str = "tailwind.toml";

/// Larger files are not read: we do not look for classes in them.
const MAX_FILE: u64 = 2 * 1024 * 1024;
/// The total amount read per template.
const MAX_TOTAL: u64 = 32 * 1024 * 1024;
const MAX_CONFIG: u64 = 64 * 1024;
const MAX_DEPTH: usize = 16;
const EXTENSIONS: &[&str] = &["html", "htm", "md"];

/// The built template CSS.
#[derive(Debug)]
pub struct StyleSheet {
    pub css: String,
    /// The `ETag` value in quotes.
    pub etag: String,
}

/// CSS of all project templates and remarks on the theme settings.
#[derive(Debug, Default)]
pub struct Styles {
    pub sheets: HashMap<String, Arc<StyleSheet>>,
    pub problems: Vec<String>,
}

/// Builds CSS for each template from the site configuration.
pub fn build(project: &Project) -> Styles {
    let root = &project.root;
    let shared = ["pages", layout::COMPONENTS, layout::MODULES].map(|d| root.join(d));
    let mut styles = Styles::default();
    for template in project.config.templates() {
        if !is_template_name(&template) {
            continue;
        }
        let dir = root.join(layout::TEMPLATES).join(&template);
        let config = match read_config(&dir.join(CONFIG)) {
            Ok(config) => config,
            Err(problem) => {
                styles.problems.push(problem);
                encre_css::Config::default()
            }
        };
        let mut sources = Sources::default();
        sources.walk(&dir, 0);
        for dir in &shared {
            sources.walk(dir, 0);
        }
        let css = encre_css::generate(sources.texts.iter().map(String::as_str), &config);
        let etag = etag(&css);
        styles
            .sheets
            .insert(template, Arc::new(StyleSheet { css, etag }));
    }
    styles
}

/// `<template>/tailwind.css`: CSS built from the project classes.
pub(crate) async fn serve(
    State(state): State<AppState>,
    UrlPath(template): UrlPath<String>,
    headers: HeaderMap,
) -> Response {
    let site = state.site().await;
    let Some(sheet) = site.styles.sheets.get(&template).cloned() else {
        return crate::error_page::plain(StatusCode::NOT_FOUND);
    };
    let etag = HeaderValue::from_str(&sheet.etag).ok();
    let fresh = headers
        .get(header::IF_NONE_MATCH)
        .zip(etag.as_ref())
        .is_some_and(|(sent, ours)| sent == ours);
    let mut response = if fresh {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        sheet.css.clone().into_response()
    };
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/css; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Some(etag) = etag {
        h.insert(header::ETAG, etag);
    }
    response
}

/// Theme settings; no file means default settings.
fn read_config(path: &Path) -> Result<encre_css::Config, String> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(encre_css::Config::default());
    };
    let shown = path.display();
    if !meta.is_file() {
        return Err(format!("{shown}: not a regular file, default theme"));
    }
    if meta.len() > MAX_CONFIG {
        return Err(format!("{shown}: larger than 64 KB, default theme"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("{shown}: {e}, default theme"))
}

/// Texts of the files searched for classes.
#[derive(Default)]
struct Sources {
    texts: Vec<String>,
    total: u64,
}

impl Sources {
    /// Walks a folder without following symbolic links or entering hidden folders.
    fn walk(&mut self, dir: &Path, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| n.starts_with('.'));
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() && !hidden {
                self.walk(&path, depth + 1);
            } else if meta.is_file() && wanted(&path) {
                self.read(&path, meta.len());
            }
        }
    }

    fn read(&mut self, path: &Path, len: u64) {
        if len > MAX_FILE || self.total + len > MAX_TOTAL {
            return;
        }
        if let Ok(text) = std::fs::read_to_string(path) {
            self.total += len;
            self.texts.push(text);
        }
    }
}

fn wanted(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn etag(css: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    css.hash(&mut hasher);
    format!("\"tw-{:016x}\"", hasher.finish())
}
