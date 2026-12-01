//! What a component adds to the page besides its output: the template's `style.css` and
//! `script.js` and the detail page's 404 status.
//!
//! The component template's `style.css` and `script.js`:
//! included in the page `<head>`, each file once, a missing one is
//! silently skipped. The address has a "modification time + size" suffix so that
//! the browser does not keep an old version.
//!
//! MiniJinja rendering is synchronous, so files are collected in a thread-local collector
//! for the duration of one [`crate::render::render`], both from the page body and from the wrapper.

use std::cell::RefCell;
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Asset {
    Style(String),
    Script(String),
}

/// What components reported to the page during rendering, besides files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effects {
    /// Respond with status 404 (the detail page's `SET_STATUS_404="Y"`).
    pub not_found: bool,
    /// Show the site's 404 page instead of the page (`SHOW_404="Y"`).
    pub show_404: bool,
    /// The response is only the output of one block (the `bx:search.title` suggestion),
    /// without the page around it.
    pub restart: bool,
}

/// The title and meta tags components set for the page (`SetTitle`,
/// `SetPageProperty`) are plain text; the wrapper escapes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Meta {
    pub title: Option<String>,
    pub browser_title: Option<String>,
    pub keywords: Option<String>,
    pub description: Option<String>,
}

#[derive(Default)]
struct Page {
    assets: Vec<Asset>,
    effects: Effects,
    meta: Meta,
    views: crate::views::Views,
    chain: crate::chain::Chain,
    /// Output that replaces the whole page (the first one requested).
    restart: Option<String>,
    /// What has already been output once on the page.
    once: Vec<&'static str>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

/// Collection for the duration of a render; restores the outer collection when done.
pub struct Collect {
    outer: Option<Page>,
}

pub fn collect() -> Collect {
    collect_page(Page::default())
}

/// The second page pass: breadcrumb items are already known.
pub(crate) fn collect_with_chain(items: crate::chain::Items) -> Collect {
    collect_page(Page {
        chain: crate::chain::Chain::preset(items),
        ..Page::default()
    })
}

fn collect_page(page: Page) -> Collect {
    let outer = PAGE.with(|p| p.borrow_mut().replace(page));
    Collect { outer }
}

impl Collect {
    /// Breadcrumb items, if some were added after it was output.
    pub(crate) fn late_chain(&self) -> Option<crate::chain::Items> {
        PAGE.with(|p| p.borrow().as_ref().and_then(|page| page.chain.late()))
    }

    /// Inserts the collected files into the page `<head>`.
    pub fn finish(self, html: String) -> (String, Effects) {
        let page = PAGE.with(|p| p.borrow_mut().take()).unwrap_or_default();
        if let Some(only) = page.restart {
            let effects = Effects {
                restart: true,
                ..Effects::default()
            };
            return (only, effects);
        }
        let html = page.views.apply(html);
        (inject(html, &page.assets), page.effects)
    }
}

impl Drop for Collect {
    fn drop(&mut self) {
        let outer = self.outer.take();
        PAGE.with(|p| *p.borrow_mut() = outer);
    }
}

/// Marks an effect for the page being rendered.
pub fn effect(change: impl FnOnce(&mut Effects)) {
    PAGE.with(|p| {
        if let Some(page) = p.borrow_mut().as_mut() {
            change(&mut page.effects);
        }
    });
}

/// Replace the output of the page being rendered with `html`; a request
/// after the first does not change the response.
pub(crate) fn restart(html: String) {
    PAGE.with(|p| {
        if let Some(page) = p.borrow_mut().as_mut() {
            page.restart.get_or_insert(html);
        }
    });
}

/// `true` on the first call with `key` during a page render: a shared script
/// is output once. Outside a render, always `true`.
pub(crate) fn first(key: &'static str) -> bool {
    PAGE.with(|p| match p.borrow_mut().as_mut() {
        Some(page) if page.once.contains(&key) => false,
        Some(page) => {
            page.once.push(key);
            true
        }
        None => true,
    })
}

/// Deferred output of the page being rendered (`crate::views`).
pub(crate) fn with_chain<T>(f: impl FnOnce(&mut crate::chain::Chain) -> T) -> Option<T> {
    PAGE.with(|p| p.borrow_mut().as_mut().map(|page| f(&mut page.chain)))
}

pub(crate) fn with_meta<T>(f: impl FnOnce(&mut Meta) -> T) -> Option<T> {
    PAGE.with(|p| p.borrow_mut().as_mut().map(|page| f(&mut page.meta)))
}

pub(crate) fn with_views<T>(f: impl FnOnce(&mut crate::views::Views) -> T) -> Option<T> {
    PAGE.with(|p| p.borrow_mut().as_mut().map(|page| f(&mut page.views)))
}

/// `?<time><size>` and the file name: the `.min` version if it is non-empty and newer.
fn versioned(dir: &Path, name: &str, min: &str) -> Option<(String, String)> {
    let stamp = |file: &str| -> Option<(u64, u64)> {
        let meta = std::fs::symlink_metadata(dir.join(file)).ok()?;
        if !meta.is_file() {
            return None;
        }
        let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some((time.as_secs(), meta.len()))
    };
    let base = stamp(name)?;
    let (file, (time, size)) = match stamp(min) {
        Some(m) if m.1 > 0 && m.0 >= base.0 => (min, m),
        _ => (name, base),
    };
    Some((file.to_owned(), format!("{time}{size}")))
}

/// Registers the files of a component template folder. `dir` is the folder on disk,
/// `url` is its address on the site. Does nothing outside a page render.
pub fn component(dir: &Path, url: &str) {
    let active = PAGE.with(|p| p.borrow().is_some());
    if !active {
        return;
    }
    let mut found = Vec::new();
    if let Some((file, v)) = versioned(dir, "style.css", "style.min.css") {
        found.push(Asset::Style(format!("{url}/{file}?{v}")));
    }
    if let Some((file, v)) = versioned(dir, "script.js", "script.min.js") {
        found.push(Asset::Script(format!("{url}/{file}?{v}")));
    }
    PAGE.with(|p| {
        if let Some(page) = p.borrow_mut().as_mut() {
            for asset in found {
                if !page.assets.contains(&asset) {
                    page.assets.push(asset);
                }
            }
        }
    });
}

fn attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Styles go before the first `<link rel="stylesheet"` in `<head>` (site template
/// styles override component styles), otherwise before `</head>`; scripts go
/// before `</head>`. Without `<head>` the page does not change.
fn inject(mut html: String, assets: &[Asset]) -> String {
    if assets.is_empty() {
        return html;
    }
    let lower = html.to_ascii_lowercase();
    let Some(head_end) = lower.find("</head>") else {
        return html;
    };
    let mut styles = String::new();
    let mut scripts = String::new();
    for asset in assets {
        match asset {
            Asset::Style(url) => styles.push_str(&format!(
                "<link href=\"{}\" type=\"text/css\" rel=\"stylesheet\">\n",
                attr(url)
            )),
            Asset::Script(url) => {
                scripts.push_str(&format!("<script src=\"{}\"></script>\n", attr(url)));
            }
        }
    }
    let first_style = lower[..head_end]
        .match_indices("<link")
        .map(|(i, _)| i)
        .find(|&i| {
            let end = lower[i..head_end].find('>').map_or(head_end, |e| i + e);
            lower[i..end].contains("stylesheet")
        });
    html.insert_str(head_end, &scripts);
    html.insert_str(first_style.unwrap_or(head_end), &styles);
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_go_before_site_styles_scripts_before_head_end() {
        let html = "<html><head><title>x</title><link rel=\"canonical\" href=\"/\">\
                    <link rel=\"stylesheet\" href=\"/t.css\"></head><body></body></html>";
        let out = inject(
            html.to_owned(),
            &[
                Asset::Style("/c/style.css?1".into()),
                Asset::Script("/c/script.js?1".into()),
            ],
        );
        let style = out.find("/c/style.css").unwrap_or(usize::MAX);
        let site = out.find("/t.css").unwrap_or(0);
        let script = out.find("/c/script.js").unwrap_or(usize::MAX);
        let head_end = out.find("</head>").unwrap_or(0);
        assert!(style < site && site < script && script < head_end, "{out}");
        assert_eq!(
            inject("<p>x</p>".into(), &[Asset::Style("/a".into())]),
            "<p>x</p>"
        );
    }

    #[test]
    fn collected_only_inside_render_and_once() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("style.css"), "a{}").unwrap_or_default();
        component(dir.path(), "/x");
        let guard = collect();
        component(dir.path(), "/x");
        component(dir.path(), "/x");
        let (out, _) = guard.finish("<head></head>".into());
        assert_eq!(out.matches("/x/style.css?").count(), 1, "{out}");
        assert!(!out.contains("script"), "{out}");
    }
}
