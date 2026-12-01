//! `arParams` of standard components: defaults for empty parameters
//! and reading values.

use serde_json::{json, Map, Value};

/// Shared by `news.list` and `news.detail`.
const COMMON: &[(&str, &str)] = &[
    ("IBLOCK_TYPE", "news"),
    ("CHECK_DATES", "Y"),
    ("ACTIVE_DATE_FORMAT", "d.m.Y"),
    ("SET_TITLE", "Y"),
    ("SET_BROWSER_TITLE", "Y"),
    ("SET_META_KEYWORDS", "Y"),
    ("SET_META_DESCRIPTION", "Y"),
    ("SET_LAST_MODIFIED", "N"),
    ("INCLUDE_IBLOCK_INTO_CHAIN", "Y"),
    ("ADD_SECTIONS_CHAIN", "Y"),
    ("STRICT_SECTION_CHECK", "N"),
    ("USE_PERMISSIONS", "N"),
    ("CACHE_TYPE", "A"),
    ("CACHE_GROUPS", "Y"),
    ("DISPLAY_TOP_PAGER", "N"),
    ("DISPLAY_BOTTOM_PAGER", "Y"),
    ("PAGER_SHOW_ALL", "N"),
    ("PAGER_TEMPLATE", ""),
    ("SET_STATUS_404", "N"),
    ("SHOW_404", "N"),
    ("MESSAGE_404", ""),
    ("DISPLAY_DATE", "Y"),
    ("DISPLAY_NAME", "Y"),
    ("DISPLAY_PICTURE", "Y"),
    ("DISPLAY_PREVIEW_TEXT", "Y"),
];

const LIST: &[(&str, &str)] = &[
    ("SORT_BY1", "ACTIVE_FROM"),
    ("SORT_ORDER1", "DESC"),
    ("FILTER_NAME", ""),
    ("DETAIL_URL", ""),
    ("SECTION_URL", ""),
    ("IBLOCK_URL", ""),
    ("PARENT_SECTION", ""),
    ("PARENT_SECTION_CODE", ""),
    ("INCLUDE_SUBSECTIONS", "Y"),
    ("HIDE_LINK_WHEN_NO_DETAIL", "N"),
    ("PAGER_TITLE", ""),
    ("PAGER_SHOW_ALWAYS", "N"),
    ("PAGER_DESC_NUMBERING", "N"),
    ("PAGER_BASE_LINK_ENABLE", "N"),
    ("CACHE_FILTER", "N"),
];

const DETAIL: &[(&str, &str)] = &[
    ("ELEMENT_ID", ""),
    ("ELEMENT_CODE", ""),
    ("SECTION_ID", ""),
    ("SECTION_CODE", ""),
    ("IBLOCK_URL", ""),
    ("DETAIL_URL", ""),
    ("META_KEYWORDS", "-"),
    ("META_DESCRIPTION", "-"),
    ("BROWSER_TITLE", "-"),
    ("ADD_ELEMENT_CHAIN", "N"),
    ("SET_CANONICAL_URL", "N"),
    ("PAGER_TITLE", ""),
];

fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

fn fill(params: &mut Map<String, Value>, defaults: &[(&str, &str)]) {
    for (key, default) in defaults {
        if params.get(*key).is_none_or(empty) {
            params.insert((*key).to_owned(), json!(default));
        }
    }
}

/// Component parameters with defaults; keys are upper case.
pub fn normalize(component: &str, given: &Map<String, Value>) -> Map<String, Value> {
    let mut params: Map<String, Value> = given
        .iter()
        .map(|(k, v)| (k.to_ascii_uppercase(), v.clone()))
        .collect();
    fill(&mut params, COMMON);
    if component == "news.detail" {
        fill(&mut params, DETAIL);
    } else {
        fill(&mut params, LIST);
        if params.get("NEWS_COUNT").is_none_or(empty) {
            params.insert("NEWS_COUNT".into(), json!(20));
        }
        // The second sort: `SORT ASC`, and if the first is `SORT`, then `ID DESC`.
        let first_is_sort = text(&params, "SORT_BY1").eq_ignore_ascii_case("SORT");
        let (by, order) = if first_is_sort {
            ("ID", "DESC")
        } else {
            ("SORT", "ASC")
        };
        fill(&mut params, &[("SORT_BY2", by), ("SORT_ORDER2", order)]);
    }
    if params.get("CACHE_TIME").is_none_or(empty) {
        params.insert("CACHE_TIME".into(), json!(36_000_000));
    }
    for key in ["FIELD_CODE", "PROPERTY_CODE"] {
        if params.get(key).is_none_or(empty) {
            params.insert(key.into(), json!([]));
        }
    }
    params
}

/// A string parameter value.
pub fn text(params: &Map<String, Value>, key: &str) -> String {
    match params.get(key) {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => (if *b { "Y" } else { "N" }).to_owned(),
        _ => String::new(),
    }
}

/// A `Y`/`N` flag.
pub fn flag(params: &Map<String, Value>, key: &str) -> bool {
    text(params, key).eq_ignore_ascii_case("Y")
}

/// An integer parameter value.
pub fn int(params: &Map<String, Value>, key: &str) -> Option<i64> {
    text(params, key).parse().ok()
}

/// A code list: an array or a comma-separated string; empty ones are dropped.
pub fn codes(params: &Map<String, Value>, key: &str) -> Vec<String> {
    let items: Vec<String> = match params.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        Some(Value::String(s)) => s.split(',').map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    items
        .into_iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_fill_empty_values() {
        let given = json!({"iblock_id": "1", "SORT_BY1": "SORT", "NEWS_COUNT": ""});
        let Value::Object(given) = given else {
            unreachable!()
        };
        let p = normalize("news.list", &given);
        assert_eq!(p["IBLOCK_ID"], "1");
        assert_eq!(p["NEWS_COUNT"], 20);
        assert_eq!(p["SORT_BY2"], "ID");
        assert_eq!(p["SORT_ORDER2"], "DESC");
        assert_eq!(p["CHECK_DATES"], "Y");
        let given = json!({"FIELD_CODE": ["code", ""], "PROPERTY_CODE": "SOURCE, KIND,"});
        let Value::Object(given) = given else {
            unreachable!()
        };
        let p = normalize("news.detail", &given);
        assert_eq!(codes(&p, "FIELD_CODE"), ["CODE"]);
        assert_eq!(codes(&p, "PROPERTY_CODE"), ["SOURCE", "KIND"]);
        assert_eq!(p["META_KEYWORDS"], "-");
    }
}
