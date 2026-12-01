//! What `news.list` and `news.detail` do to the page besides their output:
//! the title, meta tags and breadcrumb
//! items: `SetTitle`, `SetPageProperty`, `AddChainItem`.
//! `arResult` values are escaped; they go to the page as plain text,
//! and the wrapper escapes them itself.

use bystrex_core::compat::text::unescape;
use serde_json::{Map, Value as Json};

use crate::assets::Meta;
use crate::compat::params::{flag, text};

fn get<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Json::as_str)
}

fn filled<'a>(v: &'a Json, key: &str) -> Option<&'a str> {
    get(v, key).filter(|s| !s.is_empty())
}

fn set(change: impl FnOnce(&mut Meta)) {
    crate::assets::with_meta(change);
}

/// Applies the actions of component `name` to the page being rendered.
pub(crate) fn apply(name: &str, params: &Map<String, Json>, result: &Json) {
    match name {
        "news.list" => list(params, result),
        "news.detail" => detail(params, result),
        _ => {}
    }
}

/// `SECTION.PATH` sections: the section's SEO title or name, the link is the section address.
fn sections(result: &Json) {
    let path = result.pointer("/SECTION/PATH").and_then(Json::as_array);
    for s in path.into_iter().flatten() {
        let title = s
            .pointer("/IPROPERTY_VALUES/SECTION_PAGE_TITLE")
            .and_then(Json::as_str)
            .filter(|t| !t.is_empty())
            .or_else(|| get(s, "NAME"))
            .unwrap_or_default();
        crate::chain::push(title, get(s, "~SECTION_PAGE_URL"));
    }
}

fn list(params: &Map<String, Json>, result: &Json) {
    // Only a section list has SEO values; empty ones are `[]`.
    let seo = result.get("IPROPERTY_VALUES").filter(|v| v.is_object());
    let seo = |key: &str| seo.and_then(|v| filled(v, key)).map(unescape);
    if flag(params, "SET_TITLE") {
        let title = seo("SECTION_PAGE_TITLE").or_else(|| get(result, "NAME").map(unescape));
        if let Some(title) = title {
            set(|m| m.title = Some(title));
        }
    }
    for (param, key, field) in [
        ("SET_BROWSER_TITLE", "SECTION_META_TITLE", Field::Browser),
        (
            "SET_META_KEYWORDS",
            "SECTION_META_KEYWORDS",
            Field::Keywords,
        ),
        (
            "SET_META_DESCRIPTION",
            "SECTION_META_DESCRIPTION",
            Field::Description,
        ),
    ] {
        if let Some(value) = seo(key).filter(|_| flag(params, param)) {
            set(|m| *field.of(m) = Some(value));
        }
    }
    let section = result.get("SECTION").is_some_and(Json::is_object);
    let with_sections = flag(params, "ADD_SECTIONS_CHAIN") && section;
    if flag(params, "INCLUDE_IBLOCK_INTO_CHAIN") {
        if let Some(name) = get(result, "NAME") {
            let own = text(params, "IBLOCK_URL");
            let url = if own.is_empty() {
                get(result, "~LIST_PAGE_URL").unwrap_or_default().to_owned()
            } else {
                own
            };
            crate::chain::push(name, with_sections.then_some(url.as_str()));
        }
    }
    if with_sections {
        sections(result);
    }
}

fn detail(params: &Map<String, Json>, result: &Json) {
    let tags = result.get("META_TAGS").cloned().unwrap_or(Json::Null);
    if flag(params, "SET_TITLE") {
        if let Some(title) = get(&tags, "TITLE") {
            set(|m| m.title = Some(unescape(title)));
        }
    }
    for (param, key, field) in [
        ("SET_BROWSER_TITLE", "BROWSER_TITLE", Field::Browser),
        ("SET_META_KEYWORDS", "KEYWORDS", Field::Keywords),
        ("SET_META_DESCRIPTION", "DESCRIPTION", Field::Description),
    ] {
        if let Some(value) = filled(&tags, key).filter(|_| flag(params, param)) {
            let value = unescape(value);
            set(|m| *field.of(m) = Some(value));
        }
    }
    if flag(params, "INCLUDE_IBLOCK_INTO_CHAIN") {
        if let Some(name) = result.pointer("/IBLOCK/NAME").and_then(Json::as_str) {
            crate::chain::push(name, get(result, "~LIST_PAGE_URL"));
        }
    }
    if flag(params, "ADD_SECTIONS_CHAIN") {
        sections(result);
    }
    if flag(params, "ADD_ELEMENT_CHAIN") {
        if let Some(title) = get(&tags, "ELEMENT_CHAIN") {
            crate::chain::push(title, None);
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Browser,
    Keywords,
    Description,
}

impl Field {
    fn of(self, meta: &mut Meta) -> &mut Option<String> {
        match self {
            Field::Browser => &mut meta.browser_title,
            Field::Keywords => &mut meta.keywords,
            Field::Description => &mut meta.description,
        }
    }
}

/// The wrapper context with the title and meta tags from components: `SetTitle`
/// changes the page title and, if the window title is not set, that too.
pub(crate) fn seo(ctx: &Json, meta: &Meta) -> Option<Json> {
    if *meta == Meta::default() {
        return None;
    }
    let mut ctx = ctx.clone();
    let seo = ctx.get_mut("seo").and_then(Json::as_object_mut)?;
    if let Some(title) = &meta.title {
        seo.insert("h1".into(), Json::from(title.as_str()));
    }
    if let Some(title) = meta.browser_title.as_ref().or(meta.title.as_ref()) {
        seo.insert("title".into(), Json::from(title.as_str()));
    }
    for (key, value) in [
        ("keywords", &meta.keywords),
        ("description", &meta.description),
    ] {
        if let Some(value) = value {
            seo.insert(key.into(), Json::from(value.as_str()));
        }
    }
    Some(ctx)
}
