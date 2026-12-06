//! schema.org markup in `<script type="application/ld+json">` for search
//! engines and assistants: `BreadcrumbList` with the breadcrumbs, `Article`
//! with `bx:news.detail`, and `{{ ld_json(value) }}` for site templates.
//!
//! The JSON is written with `<`, `>` and `&` as `\u003c`, `\u003e`, `\u0026`:
//! a value with `</script>` or `<!--` cannot end the block.

use minijinja::{Environment, State, Value};
use serde_json::{json, Value as Json};

/// The script block for a JSON value.
pub(crate) fn script(value: &Json) -> String {
    let text = value.to_string();
    let mut out = String::with_capacity(text.len() + 48);
    out.push_str("<script type=\"application/ld+json\">");
    for c in text.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.push_str("</script>");
    out
}

/// The site address from the page context, without the trailing slash.
fn base(state: &State) -> String {
    state
        .lookup("site")
        .and_then(|s| s.get_attr("base_url").ok())
        .and_then(|v| v.as_str().map(|s| s.trim_end_matches('/').to_owned()))
        .unwrap_or_default()
}

/// An absolute address of a site path; other schemes are dropped.
fn absolute(base: &str, url: &str) -> Option<String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        return Some(url.to_owned());
    }
    (url.starts_with('/') && !url.starts_with("//")).then(|| format!("{base}{url}"))
}

/// `BreadcrumbList` of breadcrumb items `{title, url}`; `None` for an empty list.
pub(crate) fn breadcrumbs(state: &State, items: &Value) -> Option<String> {
    let items: Vec<Json> = serde_json::to_value(items).ok()?.as_array()?.clone();
    let base = base(state);
    let list: Vec<Json> = items
        .iter()
        .filter_map(|i| {
            let title = i["title"].as_str()?.trim();
            (!title.is_empty()).then_some((title, i["url"].as_str()))
        })
        .enumerate()
        .map(|(n, (title, url))| {
            let mut item = json!({"@type": "ListItem", "position": n + 1, "name": title});
            if let Some(url) = url.and_then(|u| absolute(&base, u)) {
                item["item"] = url.into();
            }
            item
        })
        .collect();
    (!list.is_empty()).then(|| {
        script(&json!({
            "@context": "https://schema.org",
            "@type": "BreadcrumbList",
            "itemListElement": list,
        }))
    })
}

/// `Article` of a `bx:news.detail` result.
fn article(state: &State, result: &Value) -> Option<String> {
    let r = serde_json::to_value(result).ok()?;
    let name = r["~NAME"].as_str().or(r["NAME"].as_str())?;
    let base = base(state);
    let mut a = json!({"@context": "https://schema.org", "@type": "Article", "headline": name});
    if let Some(url) = r["~DETAIL_PAGE_URL"]
        .as_str()
        .and_then(|u| absolute(&base, u))
    {
        a["url"] = url.into();
    }
    if let Some(date) = r["ACTIVE_FROM"].as_str().filter(|d| !d.is_empty()) {
        a["datePublished"] = date.into();
    }
    if let Some(text) = r["~PREVIEW_TEXT"].as_str().filter(|t| !t.is_empty()) {
        a["description"] = text.chars().take(500).collect::<String>().into();
    }
    if let Some(src) = r["DETAIL_PICTURE"]["SRC"]
        .as_str()
        .and_then(|u| absolute(&base, u))
    {
        a["image"] = src.into();
    }
    Some(script(&a))
}

pub(crate) fn register(env: &mut Environment) {
    env.add_function("ld_json", |v: Value| {
        let json = serde_json::to_value(&v).unwrap_or(Json::Null);
        Value::from_safe_string(script(&json))
    });
    env.add_function("ld_article", |state: &State, result: Value| {
        Value::from_safe_string(article(state, &result).unwrap_or_default())
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn script_cannot_be_closed_by_a_value() {
        let s =
            super::script(&serde_json::json!({"name": "</script><script>alert(1)</script><!--"}));
        assert_eq!(s.matches("</script>").count(), 1);
        assert!(!s.contains("<!--") && s.contains("\\u003c/script\\u003e"));
    }

    #[test]
    fn only_site_and_web_addresses() {
        assert_eq!(
            super::absolute("https://a.test", "/x/").as_deref(),
            Some("https://a.test/x/")
        );
        assert_eq!(
            super::absolute("https://a.test", "javascript:alert(1)"),
            None
        );
        assert_eq!(super::absolute("https://a.test", "//evil.test/"), None);
    }
}
