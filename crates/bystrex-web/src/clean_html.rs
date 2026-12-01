//! Sanitizing content HTML from those not trusted with "raw" HTML.
//!
//! The text of an `html` element is output on the site as is. If it is written by
//! an editor without administrator rights or an integration with an API key, a script in
//! the text would run for an administrator who opens the page, on their behalf.
//! So such HTML passes an allowlist: ordinary markup stays, while
//! `<script>`, `<style>`, `<iframe>`, `on*` handlers and `javascript:` addresses
//! are removed.

use serde_json::{Map, Value};

use bystrex_core::schema::{IblockSchema, PropertyType};

/// Safe HTML from `html`: text markup, links, images, tables.
pub fn clean(html: &str) -> String {
    ammonia::Builder::default()
        .add_generic_attributes(["class"])
        .add_tags(["figure", "figcaption"])
        .clean(html)
        .to_string()
}

/// Who sent the element's HTML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlTrust {
    /// An administrator, site and module code: HTML is kept as is.
    Raw,
    /// An editor without administrator rights, an API key: HTML is sanitized.
    Clean,
}

/// The element text and its type in the database, for an update that passes only the type.
pub struct StoredText<'a> {
    pub preview: (Option<&'a str>, Option<&'a str>),
    pub detail: (Option<&'a str>, Option<&'a str>),
}

/// Sanitizes element fields: preview and detail texts of type `html` (a type
/// given neither in the fields nor in the database is also `html`, as on output) and values
/// of "HTML/text" properties. Changing the type to `html` without new text sanitizes
/// the text from the database: otherwise "raw" text would become markup.
pub fn clean_element(
    fields: &mut Map<String, Value>,
    schema: Option<&IblockSchema>,
    stored: Option<StoredText<'_>>,
) {
    let pairs = [
        (
            "PREVIEW_TEXT",
            "PREVIEW_TEXT_TYPE",
            stored.as_ref().map(|s| s.preview),
        ),
        (
            "DETAIL_TEXT",
            "DETAIL_TEXT_TYPE",
            stored.as_ref().map(|s| s.detail),
        ),
    ];
    for (text, kind, (old_text, old_kind)) in
        pairs.map(|(t, k, s)| (t, k, s.unwrap_or((None, None))))
    {
        // Not a string: treat it as markup; extra sanitizing is safer than skipping.
        let new_kind = fields.get(kind).map(|v| v.as_str().unwrap_or("html"));
        let kind_given = new_kind.is_some();
        // As on write: `html` is markup, any other value is text.
        let plain = new_kind
            .or(old_kind)
            .is_some_and(|k| !k.trim().eq_ignore_ascii_case("html"));
        if plain {
            continue;
        }
        match fields.get_mut(text) {
            Some(value) => clean_strings(value),
            None => {
                if let (true, Some(old)) = (kind_given, old_text) {
                    fields.insert(text.into(), Value::String(clean(old)));
                }
            }
        }
    }
    let Some(schema) = schema else {
        return;
    };
    let Some(Value::Object(props)) = fields.get_mut("PROPERTY_VALUES") else {
        return;
    };
    for property in &schema.properties {
        if property.kind != PropertyType::Html {
            continue;
        }
        if let Some(value) = props.get_mut(&property.code) {
            clean_strings(value);
        }
    }
}

/// All strings inside a value, except the service `TYPE`.
fn clean_strings(value: &mut Value) {
    match value {
        Value::String(text) => *text = clean(text),
        Value::Array(items) => items.iter_mut().for_each(clean_strings),
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if key != "TYPE" {
                    clean_strings(item);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strips_scripts_keeps_markup() {
        let dirty = r#"<p class="lead">Price <b>100</b> &amp; <a href="javascript:alert(1)">here</a></p><script>alert(1)</script><img src="/upload/a.jpg" onerror="alert(1)"><iframe src="https://evil"></iframe>"#;
        let out = clean(dirty);
        assert!(
            out.contains(r#"<p class="lead">Price <b>100</b> &amp; "#),
            "{out}"
        );
        assert!(!out.contains("script"), "{out}");
        assert!(!out.contains("javascript"), "{out}");
        assert!(!out.contains("onerror"), "{out}");
        assert!(!out.contains("iframe"), "{out}");
        assert!(out.contains(r#"<img src="/upload/a.jpg">"#), "{out}");
    }

    #[test]
    fn plain_text_untouched() {
        let mut fields = json!({
            "PREVIEW_TEXT": "<script>x</script>",
            "PREVIEW_TEXT_TYPE": "text",
            "DETAIL_TEXT": "<script>x</script><p>ok</p>",
        });
        let Value::Object(map) = &mut fields else {
            unreachable!()
        };
        clean_element(map, None, None);
        assert_eq!(map["PREVIEW_TEXT"], "<script>x</script>");
        assert_eq!(map["DETAIL_TEXT"], "<p>ok</p>");
    }

    #[test]
    fn type_switch_cleans_stored_text() {
        // First "text" with a script, then the `html` type in a separate update.
        let mut map = Map::new();
        map.insert("PREVIEW_TEXT_TYPE".into(), json!("html"));
        let stored = StoredText {
            preview: (Some("<script>x</script><b>ok</b>"), Some("text")),
            detail: (None, None),
        };
        clean_element(&mut map, None, Some(stored));
        assert_eq!(map["PREVIEW_TEXT"], "<b>ok</b>");
        // The text of a "text" element is not touched without a type change.
        let mut map = Map::new();
        map.insert("DETAIL_TEXT".into(), json!("a < b"));
        let stored = StoredText {
            preview: (None, None),
            detail: (Some("x"), Some("text")),
        };
        clean_element(&mut map, None, Some(stored));
        assert_eq!(map["DETAIL_TEXT"], "a < b");
    }
}
