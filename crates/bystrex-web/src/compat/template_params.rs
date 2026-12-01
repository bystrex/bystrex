//! `arParams` as the template sees them:
//! `~KEY` pairs for given keys, flags as booleans, numbers as integers.
//! The component needs other values for the selection ([`super::params::normalize`]),
//! so normalization for the template is a separate step on top of them.

use bystrex_core::compat::text::escape_ex;
use serde_json::{json, Map, Value};

/// The key normalization rule.
#[derive(Clone, Copy)]
enum Rule {
    /// On only with `"Y"`.
    OnY,
    /// Off only with `"N"`.
    OffN,
    /// "Not equal to N", but absence means off.
    NotN,
    /// The string `"Y"`/`"N"`, `"Y"` by default.
    StrY,
    /// Absence gives `"N"`, otherwise as is.
    StrN,
    /// Absence gives `""`, otherwise as is.
    Empty,
    /// Trimmed of spaces; absence gives `""`.
    Trim,
    /// An integer as in PHP (`"7abc"` → 7); absence gives 0.
    Int,
}

const LIST: &[(&str, Rule)] = &[
    ("DISPLAY_TOP_PAGER", Rule::OnY),
    ("DISPLAY_BOTTOM_PAGER", Rule::OffN),
    ("HIDE_LINK_WHEN_NO_DETAIL", Rule::OnY),
    ("INCLUDE_SUBSECTIONS", Rule::OffN),
    ("CHECK_DATES", Rule::OffN),
    ("SET_TITLE", Rule::OffN),
    ("ADD_SECTIONS_CHAIN", Rule::OffN),
    ("INCLUDE_IBLOCK_INTO_CHAIN", Rule::OffN),
    ("CHECK_PERMISSIONS", Rule::OffN),
    ("SET_LAST_MODIFIED", Rule::OnY),
    ("CACHE_FILTER", Rule::OnY),
    ("STRICT_SECTION_CHECK", Rule::OnY),
    ("PAGER_SHOW_ALWAYS", Rule::OnY),
    ("PAGER_DESC_NUMBERING", Rule::OnY),
    ("PAGER_SHOW_ALL", Rule::OnY),
    ("USE_PERMISSIONS", Rule::OnY),
    ("SET_BROWSER_TITLE", Rule::StrY),
    ("SET_META_KEYWORDS", Rule::StrY),
    ("SET_META_DESCRIPTION", Rule::StrY),
    ("SET_STATUS_404", Rule::StrN),
    ("SHOW_404", Rule::StrN),
    ("PAGER_BASE_LINK_ENABLE", Rule::StrN),
    ("MESSAGE_404", Rule::Empty),
    ("FILE_404", Rule::Empty),
    ("PAGER_BASE_LINK", Rule::Empty),
    ("INTRANET_TOOLBAR", Rule::Empty),
    ("CACHE_GROUPS", Rule::Empty),
    ("PARENT_SECTION_CODE", Rule::Empty),
    ("PREVIEW_TRUNCATE_LEN", Rule::Int),
    ("PAGER_DESC_NUMBERING_CACHE_TIME", Rule::Int),
    ("PARENT_SECTION", Rule::Int),
    ("IBLOCK_ID", Rule::Trim),
    ("DETAIL_URL", Rule::Trim),
    ("SECTION_URL", Rule::Trim),
    ("IBLOCK_URL", Rule::Trim),
    ("PAGER_TITLE", Rule::Trim),
    ("PAGER_TEMPLATE", Rule::Trim),
];

const DETAIL: &[(&str, Rule)] = &[
    ("DISPLAY_TOP_PAGER", Rule::OnY),
    ("DISPLAY_BOTTOM_PAGER", Rule::OffN),
    ("CHECK_DATES", Rule::OffN),
    ("INCLUDE_IBLOCK_INTO_CHAIN", Rule::OffN),
    ("ADD_SECTIONS_CHAIN", Rule::OffN),
    ("SET_TITLE", Rule::OffN),
    ("ADD_ELEMENT_CHAIN", Rule::OnY),
    ("SET_LAST_MODIFIED", Rule::OnY),
    ("STRICT_SECTION_CHECK", Rule::OnY),
    ("USE_PERMISSIONS", Rule::OnY),
    ("PAGER_SHOW_ALWAYS", Rule::NotN),
    ("PAGER_SHOW_ALL", Rule::NotN),
    ("SET_BROWSER_TITLE", Rule::StrY),
    ("SET_META_KEYWORDS", Rule::StrY),
    ("SET_META_DESCRIPTION", Rule::StrY),
    ("SET_STATUS_404", Rule::StrN),
    ("SHOW_404", Rule::StrN),
    ("FILE_404", Rule::Trim),
    ("IBLOCK_ID", Rule::Int),
    ("SECTION_ID", Rule::Int),
    ("IBLOCK_URL", Rule::Trim),
    ("PAGER_TITLE", Rule::Trim),
    ("PAGER_TEMPLATE", Rule::Trim),
];

/// An integer by PHP rules: leading spaces, sign and digits; otherwise 0.
pub(crate) fn php_int(value: &Value) -> i64 {
    match value {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::Bool(b) => i64::from(*b),
        Value::String(s) => {
            let s = s.trim_start();
            let (sign, digits) = match s.strip_prefix('-') {
                Some(rest) => (-1, rest),
                None => (1, s.strip_prefix('+').unwrap_or(s)),
            };
            let end = digits
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(digits.len());
            digits[..end].parse::<i64>().map_or(0, |n| sign * n)
        }
        _ => 0,
    }
}

fn is(value: Option<&Value>, want: &str) -> bool {
    value.and_then(Value::as_str) == Some(want)
}

fn apply(rule: Rule, value: Option<&Value>) -> Value {
    match rule {
        Rule::OnY => json!(is(value, "Y")),
        Rule::OffN => json!(!is(value, "N")),
        Rule::NotN => json!(value.is_some() && !is(value, "N")),
        Rule::StrY => json!(if is(value, "N") { "N" } else { "Y" }),
        Rule::StrN => value.cloned().unwrap_or_else(|| json!("N")),
        Rule::Empty => value.cloned().unwrap_or_else(|| json!("")),
        Rule::Trim => match value {
            Some(Value::String(s)) => json!(s.trim()),
            Some(other) => other.clone(),
            None => json!(""),
        },
        Rule::Int => json!(value.map_or(0, php_int)),
    }
}

/// A code list without empty ones (`drop_zero` also drops `"0"`). The remaining keys are not
/// renumbered, as with a PHP array: with gaps it becomes a dictionary.
fn codes(value: Option<&Value>, drop_zero: bool) -> Value {
    let Some(Value::Array(items)) = value else {
        return json!([]);
    };
    let keep = |v: &Value| match v.as_str() {
        Some(s) => !(s.is_empty() || drop_zero && s == "0"),
        None => !v.is_null(),
    };
    if items.iter().all(keep) {
        return Value::Array(items.clone());
    }
    let map: Map<String, Value> = items
        .iter()
        .enumerate()
        .filter(|(_, v)| keep(v))
        .map(|(i, v)| (i.to_string(), v.clone()))
        .collect();
    if map.is_empty() {
        json!([])
    } else {
        Value::Object(map)
    }
}

/// The key value after core escaping: strings and first-level array strings.
fn escaped(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(escape_ex(s)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| match v {
                    Value::String(s) => Value::String(escape_ex(s)),
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `arParams` for the template: `given` are the call parameters, `normalized` are after
/// the component's defaults, `found_id` is the ID of the found detail record.
pub fn view(
    component: &str,
    given: &Map<String, Value>,
    normalized: &Map<String, Value>,
    found_id: Option<i64>,
) -> Map<String, Value> {
    let given: Map<String, Value> = given
        .iter()
        .map(|(k, v)| (k.to_ascii_uppercase(), v.clone()))
        .collect();
    let mut out = normalized.clone();
    for (key, raw) in &given {
        out.insert(key.clone(), escaped(raw));
        out.insert(format!("~{key}"), raw.clone());
    }
    let detail = component == "news.detail";
    let rules = if detail { DETAIL } else { LIST };
    for (key, rule) in rules {
        let value = given.get(*key).map(escaped);
        out.insert((*key).to_owned(), apply(*rule, value.as_ref()));
    }
    let (fields_zero, props_zero) = (true, detail);
    out.insert(
        "FIELD_CODE".into(),
        codes(given.get("FIELD_CODE"), fields_zero),
    );
    out.insert(
        "PROPERTY_CODE".into(),
        codes(given.get("PROPERTY_CODE"), props_zero),
    );
    if detail {
        for key in ["ELEMENT_ID", "ELEMENT_CODE", "SECTION_ID", "SECTION_CODE"] {
            let raw = given.get(key).cloned().unwrap_or_else(|| json!(""));
            out.insert(format!("~{key}"), raw);
        }
        let id = found_id.unwrap_or_else(|| given.get("ELEMENT_ID").map_or(0, php_int));
        out.insert("ELEMENT_ID".into(), json!(id));
    } else {
        let count = given.get("NEWS_COUNT").map_or(0, php_int);
        out.insert(
            "NEWS_COUNT".into(),
            json!(if count > 0 { count } else { 20 }),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(given: Value) -> Map<String, Value> {
        let given = given.as_object().cloned().unwrap_or_default();
        let normalized = super::super::params::normalize("news.list", &given);
        view("news.list", &given, &normalized, None)
    }

    /// An "input → what the template sees" example.
    #[test]
    fn list_flags_like_reference() {
        let p = list(json!({}));
        assert_eq!(p["DISPLAY_TOP_PAGER"], false);
        assert!(!p.contains_key("~DISPLAY_TOP_PAGER"));
        assert_eq!(p["DISPLAY_BOTTOM_PAGER"], true);
        assert_eq!(p["HIDE_LINK_WHEN_NO_DETAIL"], false);
        assert_eq!(p["NEWS_COUNT"], 20);

        let p = list(json!({"DISPLAY_TOP_PAGER": "N", "DISPLAY_BOTTOM_PAGER": "N"}));
        assert_eq!(p["DISPLAY_TOP_PAGER"], false);
        assert_eq!(p["~DISPLAY_TOP_PAGER"], "N");
        assert_eq!(p["DISPLAY_BOTTOM_PAGER"], false);

        let p = list(json!({"DISPLAY_TOP_PAGER": "Y", "NEWS_COUNT": "0"}));
        assert_eq!(p["DISPLAY_TOP_PAGER"], true);
        assert_eq!(p["NEWS_COUNT"], 20);

        let p = list(json!({"HIDE_LINK_WHEN_NO_DETAIL": "N", "NEWS_COUNT": 5}));
        assert_eq!(p["HIDE_LINK_WHEN_NO_DETAIL"], false);
        assert_eq!(p["NEWS_COUNT"], 5);
        assert_eq!(list(json!({"NEWS_COUNT": "7abc"}))["NEWS_COUNT"], 7);
        // `DISPLAY_*` are not normalized: templates compare them with a string.
        assert_eq!(list(json!({"DISPLAY_DATE": "N"}))["DISPLAY_DATE"], "N");
    }

    #[test]
    fn strings_escaped_with_raw_pair() {
        let p = list(json!({"PAGER_TITLE": " <b>News</b> ", "FIELD_CODE": ["", "NAME", "0"]}));
        assert_eq!(p["PAGER_TITLE"], "&lt;b&gt;News&lt;/b&gt;");
        assert_eq!(p["~PAGER_TITLE"], " <b>News</b> ");
        assert_eq!(p["FIELD_CODE"], json!({"1": "NAME"}));
    }

    #[test]
    fn detail_ids_and_show_flags() {
        let given = json!({"IBLOCK_ID": "news", "ELEMENT_CODE": "x", "PAGER_SHOW_ALL": ""});
        let given = given.as_object().cloned().unwrap_or_default();
        let normalized = super::super::params::normalize("news.detail", &given);
        let p = view("news.detail", &given, &normalized, Some(101));
        assert_eq!(p["IBLOCK_ID"], 0);
        assert_eq!(p["ELEMENT_ID"], 101);
        assert_eq!(p["~ELEMENT_ID"], "");
        assert_eq!(p["PAGER_SHOW_ALL"], true);
        assert_eq!(p["PAGER_SHOW_ALWAYS"], false);
        assert_eq!(php_int(&json!(" -12x")), -12);
    }
}
