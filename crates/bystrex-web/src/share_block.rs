//! The `main.share` block (`bitrix:main.share`): "share" links for a detail page.
//!
//! Differences from the previous system needed for security: the address and
//! title are encoded as a URI component, the absolute address is built from
//! the site's `base_url`, not from the `Host` header; there are no inline scripts:
//! the panel is shown and hidden by a `<details>` element. Service addresses are
//! their current public addresses; the closed `delicious` service is not output.

use minijinja::value::{Kwargs, Serde};
use minijinja::{Error, ErrorKind, State, Value};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::{json, Map, Value as Json};

/// Code, name, address (`{u}` is the page address, `{t}` the title), only for `ru`.
const HANDLERS: &[(&str, &str, &str, bool)] = &[
    (
        "facebook",
        "Facebook",
        "https://www.facebook.com/sharer/sharer.php?u={u}&t={t}",
        false,
    ),
    (
        "twitter",
        "X (Twitter)",
        "https://twitter.com/intent/tweet?url={u}&text={t}",
        false,
    ),
    ("vk", "VK", "https://vk.com/share.php?url={u}", true),
    (
        "lj",
        "LiveJournal",
        "https://www.livejournal.com/update.bml?event={u}&subject={t}",
        false,
    ),
    (
        "mailru",
        "Moi Mir",
        "https://connect.mail.ru/share?share_url={u}",
        true,
    ),
];

fn text(value: Option<&Json>) -> String {
    match value {
        Some(Json::String(s)) => s.trim().to_owned(),
        Some(Json::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The absolute page address: everything that is not `http(s)://…` is a path on this
/// site and is prefixed with `base_url` (`//foreign.host` and `javascript:` too).
fn absolute(url: &str, base_url: &str) -> String {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if url.is_empty() || lower.starts_with("http://") || lower.starts_with("https://") {
        return url.to_owned();
    }
    let base = base_url.trim_end_matches('/');
    let path = url.trim_start_matches('/');
    format!("{base}/{path}")
}

/// Block data: `handlers` (`code`, `name`, `href`), `hide`, `align` or
/// `error` if the page address is not set.
pub(crate) fn data(given: &Map<String, Json>, lang: &str, base_url: &str) -> Json {
    let url = absolute(&text(given.get("PAGE_URL")), base_url);
    if url.is_empty() {
        return json!({ "error": "The page address is not set", "handlers": [] });
    }
    let title = text(given.get("PAGE_TITLE"));
    // Not an array: all services (without `vk` and `mailru` for a non-Russian site);
    // an array: only the listed ones, in the service list order.
    let chosen: Option<Vec<&str>> = match given.get("HANDLERS") {
        Some(Json::Array(codes)) => Some(codes.iter().filter_map(Json::as_str).collect()),
        Some(Json::Object(codes)) => Some(codes.values().filter_map(Json::as_str).collect()),
        _ => None,
    };
    let encode = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    let (u, t) = (encode(&url), encode(&title));
    let handlers: Vec<Json> = HANDLERS
        .iter()
        .filter(|(code, _, _, ru_only)| match &chosen {
            Some(list) => list.contains(code),
            None => !*ru_only || lang == "ru",
        })
        .map(|(code, name, href, _)| {
            json!({
                "code": code,
                "name": name,
                "href": href.replace("{u}", &u).replace("{t}", &t),
            })
        })
        .collect();
    let align = if text(given.get("ALIGN")) == "right" {
        "right"
    } else {
        "left"
    };
    json!({
        "error": null,
        "handlers": handlers,
        "hide": text(given.get("HIDE")) == "Y",
        "align": align,
    })
}

/// `block("bx:main.share", …)`: parameters as in the previous system's component;
/// `SHORTEN_URL_*` are accepted and affect nothing.
pub(crate) fn run(state: &mut State, kwargs: &Kwargs) -> Result<Value, Error> {
    let mut given = Map::new();
    for key in kwargs.args() {
        let value: Value = kwargs.get(key)?;
        let json = serde_json::to_value(&value)
            .map_err(|e| Error::new(ErrorKind::InvalidOperation, e.to_string()))?;
        given.insert(key.to_owned(), json);
    }
    kwargs.assert_all_used()?;
    let site = state.lookup("site").unwrap_or_default();
    let attr = |key: &str| {
        site.get_attr(key)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let mut data = data(&given, &attr("lang"), &attr("base_url"));
    let index = crate::migrate_fns::next_include(state, "main.share");
    if let Some(map) = data.as_object_mut() {
        map.insert("index".into(), index.into());
    }
    crate::blocks::render_block(state, "main.share", Value::from(Serde(&data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(pairs: Json) -> Map<String, Json> {
        pairs.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn handlers_by_param_and_language() {
        let base = "https://example.test/";
        let all = data(&given(json!({"PAGE_URL": "/news/a/"})), "ru", base);
        let codes: Vec<&str> = all["handlers"]
            .as_array()
            .map(|h| h.iter().filter_map(|x| x["code"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(codes, ["facebook", "twitter", "vk", "lj", "mailru"]);
        let en = data(&given(json!({"PAGE_URL": "/a/"})), "en", base);
        assert_eq!(en["handlers"].as_array().map(Vec::len), Some(3));
        let none = data(
            &given(json!({"PAGE_URL": "/a/", "HANDLERS": []})),
            "ru",
            base,
        );
        assert_eq!(none["handlers"].as_array().map(Vec::len), Some(0));
        let some = data(
            &given(json!({"PAGE_URL": "/a/", "HANDLERS": ["mailru", "evil", "vk"]})),
            "en",
            base,
        );
        assert_eq!(some["handlers"][0]["code"], "vk");
        assert_eq!(some["handlers"].as_array().map(Vec::len), Some(2));
        let empty = data(&given(json!({})), "ru", base);
        assert!(empty["error"].is_string());
    }

    /// The address is built from `base_url`, values are encoded: a foreign parameter or
    /// scheme cannot be injected into the link.
    #[test]
    fn url_and_title_are_encoded() {
        let out = data(
            &given(json!({
                "PAGE_URL": "/n/?a=1&u=https://evil.test",
                "PAGE_TITLE": "\"><script>alert(1)</script> & co",
                "HANDLERS": ["facebook"],
            })),
            "ru",
            "https://example.test",
        );
        let href = out["handlers"][0]["href"].as_str().unwrap_or_default();
        assert!(
            href.starts_with("https://www.facebook.com/sharer/sharer.php?u=https%3A%2F%2Fexample%2Etest%2Fn%2F%3Fa%3D1%26u%3D"),
            "{href}"
        );
        assert!(!href.contains(['<', '>', '"', ' ']), "{href}");
        assert_eq!(href.matches('&').count(), 1, "{href}");
    }
}
