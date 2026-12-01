//! Breadcrumb items added by the page and component templates:
//! Bitrix's `$APPLICATION->AddChainItem`.
//!
//! `{{ bx_chain_add(title, url) }}` adds an item; the `bx:breadcrumbs` block
//! shows the page's items and the added ones. In Bitrix the breadcrumb is output
//! deferred and sees items added further down the page. The same here: if
//! an item is added after the breadcrumb is output, the page renders a second time with
//! the complete list ([`crate::render::render_page_with_effects`]).

use minijinja::{Environment, Error, ErrorKind, Value};
use serde_json::{json, Value as Json};

/// The item limit per page.
const MAX_ITEMS: usize = 100;
const MAX_LEN: usize = 1024;

/// Items of one render.
#[derive(Default)]
pub(crate) struct Chain {
    added: Vec<(String, Option<String>)>,
    /// The complete list of the second pass: new items are already in it.
    preset: Option<Vec<(String, Option<String>)>>,
    shown: bool,
    late: bool,
}

pub(crate) type Items = Vec<(String, Option<String>)>;

impl Chain {
    pub(crate) fn preset(items: Items) -> Self {
        Chain {
            preset: Some(items),
            ..Chain::default()
        }
    }

    fn add(&mut self, title: String, url: Option<String>) -> Result<(), Error> {
        if self.preset.is_some() {
            return Ok(());
        }
        if self.added.len() >= MAX_ITEMS {
            return Err(Error::new(
                ErrorKind::InvalidOperation,
                "too many breadcrumb items",
            ));
        }
        self.added.push((title, url));
        self.late |= self.shown;
        Ok(())
    }

    /// Items for output; marks that the breadcrumb was shown.
    fn items(&mut self) -> Items {
        self.shown = true;
        self.preset.clone().unwrap_or_else(|| self.added.clone())
    }

    /// Items, if some were added after the breadcrumb was output.
    pub(crate) fn late(&self) -> Option<Items> {
        (self.late && self.preset.is_none()).then(|| self.added.clone())
    }
}

/// A title without quote entities, as in Bitrix.
fn unquote(title: &str) -> String {
    // One by one, starting with `&amp;`, like `str_replace` with arrays.
    title
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// The item link: a site path or `http(s)://`; anything else (`javascript:`,
/// `//foreign`, control characters) gives an item without a link.
fn safe_url(url: &str) -> Option<String> {
    let url = url.trim();
    // The browser reads a backslash as `/`: `/\\foreign` is a foreign site.
    if url.is_empty()
        || url.len() > MAX_LEN
        || url.contains('\\')
        || url.chars().any(char::is_control)
    {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let local = url.starts_with('/') && !url.starts_with("//");
    let web = lower.starts_with("https://") || lower.starts_with("http://");
    let relative = !url.contains(':') && !url.starts_with("//");
    (local || web || relative).then(|| url.to_owned())
}

/// Page items `items` (`[{title, url, auto?}]`) and those added during the render.
/// An `auto` item is the page title Bystrex sets itself; added
/// items replace it.
pub(crate) fn merge(items: Value) -> Value {
    let added = crate::assets::with_chain(Chain::items).unwrap_or_default();
    if added.is_empty() {
        return items;
    }
    let mut list: Vec<Json> = serde_json::to_value(&items)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    while list
        .last()
        .is_some_and(|c| c.get("auto").and_then(Json::as_bool) == Some(true))
    {
        list.pop();
    }
    list.extend(
        added
            .into_iter()
            .map(|(title, url)| json!({ "title": title, "url": url })),
    );
    Value::from(minijinja::value::Serde(&list))
}

/// An item from a component (`AddChainItem` with `bUnQuote`): the title is the escaped
/// `arResult` value. Items beyond the limit are silently not added.
pub(crate) fn push(title: &str, url: Option<&str>) {
    let title: String = unquote(title).chars().take(MAX_LEN).collect();
    let url = url.and_then(safe_url);
    let _ = crate::assets::with_chain(|c| c.add(title, url));
}

/// `bx_chain_add(title, link = "", unquote = true)`.
pub fn register(env: &mut Environment<'static>) {
    env.add_function(
        "bx_chain_add",
        |title: Value, url: Option<Value>, unquote_title: Option<bool>| -> Result<Value, Error> {
            let text = |v: &Value| {
                if v.is_undefined() || v.is_none() {
                    String::new()
                } else {
                    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
                }
            };
            let mut title = text(&title);
            if unquote_title.unwrap_or(true) {
                title = unquote(&title);
            }
            let title: String = title.chars().take(MAX_LEN).collect();
            let url = url.as_ref().map(text).and_then(|u| safe_url(&u));
            crate::assets::with_chain(|c| c.add(title, url)).transpose()?;
            Ok(Value::from_safe_string(String::new()))
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_titles() {
        for ok in ["/about/", "news/1/", "https://example.test/a", "?page=2"] {
            assert_eq!(safe_url(ok).as_deref(), Some(ok), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "//evil.test/",
            "/\\evil.test",
            "data:text/html,x",
            "/a\nb",
            "",
        ] {
            assert_eq!(safe_url(bad), None, "{bad:?}");
        }
        assert_eq!(unquote("&quot;A&quot; &amp;lt;"), "\"A\" <");
    }

    #[test]
    fn late_items_ask_for_second_pass() {
        let mut chain = Chain::default();
        assert!(chain.add("A".into(), None).is_ok());
        assert_eq!(chain.items().len(), 1);
        assert!(chain.late().is_none());
        assert!(chain.add("B".into(), None).is_ok());
        assert_eq!(chain.late().map(|i| i.len()), Some(2));
        let mut second = Chain::preset(vec![("A".into(), None), ("B".into(), None)]);
        assert!(second.add("A".into(), None).is_ok());
        assert_eq!(second.items().len(), 2);
        assert!(second.late().is_none());
        let mut full = Chain::default();
        for _ in 0..MAX_ITEMS {
            assert!(full.add(String::new(), None).is_ok());
        }
        assert!(full.add(String::new(), None).is_err());
    }
}
