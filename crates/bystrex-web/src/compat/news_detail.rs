//! `news.detail`: the element detail page.

use bystrex_core::compat::text::escape_ex;
use bystrex_core::Project;
use bystrex_db::getlist::{self, ListParams};
use bystrex_db::{elements, Db};
use serde_json::{json, Map, Value};

use super::item::{build, Shape};
use super::loader::Loader;
use super::news_list::{keep, select};
use super::params::{codes, flag, int, normalize, text};
use super::records::{self, DETAIL_PATH};
use super::urls::{replace, UrlTemplates};
use super::{iblock, nav, target, ComponentData, PageRequest};
use crate::error::WebError;

/// Element row fields on the detail page after those selected in `FIELD_CODE`;
/// `CANONICAL_PAGE_URL` only with `SET_CANONICAL_URL=Y`.
const BASE: &[&str] = &[
    "ID",
    "NAME",
    "IBLOCK_ID",
    "IBLOCK_SECTION_ID",
    "DETAIL_TEXT",
    "DETAIL_TEXT_TYPE",
    "PREVIEW_TEXT",
    "PREVIEW_TEXT_TYPE",
    "DETAIL_PICTURE",
    "TIMESTAMP_X",
    "ACTIVE_FROM",
    "LIST_PAGE_URL",
    "DETAIL_PAGE_URL",
    "CANONICAL_PAGE_URL",
    "LANG_DIR",
    "CODE",
    "EXTERNAL_ID",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_EXTERNAL_ID",
    "LID",
];

/// Detail text pages. The separator is exactly `<BREAK />`;
/// for `text` type text the value is already escaped.
pub fn split_pages(text: &str, html: bool) -> Vec<&str> {
    let mark = if html { "<BREAK />" } else { "&lt;BREAK /&gt;" };
    text.split(mark).collect()
}

/// A meta tag source parameter: `-` or empty means no source.
fn source(params: &Map<String, Value>, key: &str) -> Option<String> {
    let code = text(params, key);
    (!code.is_empty() && code != "-").then(|| code.to_ascii_uppercase())
}

/// The element selection condition; `None` means the element certainly will not be found.
fn element_filter(params: &Map<String, Value>, iblock_id: i64) -> Option<Map<String, Value>> {
    let mut filter = Map::new();
    filter.insert("IBLOCK_ID".into(), json!(iblock_id));
    filter.insert("ACTIVE".into(), json!("Y"));
    if flag(params, "CHECK_DATES") {
        filter.insert("ACTIVE_DATE".into(), json!("Y"));
    }
    let id = text(params, "ELEMENT_ID");
    let code = text(params, "ELEMENT_CODE");
    if !id.is_empty() {
        // A non-numeric `ELEMENT_ID` means "not found", not a search by code.
        filter.insert("ID".into(), json!(id.parse::<i64>().ok()?));
    } else if !code.is_empty() {
        filter.insert("=CODE".into(), json!(code));
    } else {
        return None;
    }
    if let Some(section) = int(params, "SECTION_ID").filter(|id| *id > 0) {
        filter.insert("SECTION_ID".into(), json!(section));
    } else {
        let section = text(params, "SECTION_CODE");
        if !section.is_empty() {
            filter.insert("SECTION_CODE".into(), json!(section));
        }
    }
    Some(filter)
}

fn seo(item: &Map<String, Value>, key: &str) -> Option<String> {
    item.get("IPROPERTY_VALUES")?
        .get(key)?
        .as_str()
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// A property value for a meta tag: the escaped `VALUE`, a list is space-separated.
fn property_text(item: &Map<String, Value>, code: &str) -> Option<String> {
    let value = item.get("PROPERTIES")?.get(code)?.get("VALUE")?;
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// `META_TAGS`: each key only with its own flag.
fn meta_tags(params: &Map<String, Value>, item: &Map<String, Value>, name: &str) -> Option<Value> {
    let title = seo(item, "ELEMENT_PAGE_TITLE").unwrap_or_else(|| escape_ex(name));
    let from = |param: &str, field: bool, key: &str| {
        let code = source(params, param);
        code.as_deref()
            .and_then(|c| property_text(item, c))
            .or_else(|| {
                let c = code.as_deref().filter(|_| field)?;
                item.get(c)?
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| seo(item, key))
            .unwrap_or_default()
    };
    let mut tags = Map::new();
    if flag(params, "SET_TITLE") {
        tags.insert("TITLE".into(), json!(title));
    }
    if flag(params, "ADD_ELEMENT_CHAIN") {
        tags.insert("ELEMENT_CHAIN".into(), json!(title));
    }
    if flag(params, "SET_BROWSER_TITLE") {
        let value = from("BROWSER_TITLE", true, "ELEMENT_META_TITLE");
        tags.insert("BROWSER_TITLE".into(), json!(value));
    }
    if flag(params, "SET_META_KEYWORDS") {
        let value = from("META_KEYWORDS", false, "ELEMENT_META_KEYWORDS");
        tags.insert("KEYWORDS".into(), json!(value));
    }
    if flag(params, "SET_META_DESCRIPTION") {
        let value = from("META_DESCRIPTION", false, "ELEMENT_META_DESCRIPTION");
        tags.insert("DESCRIPTION".into(), json!(value));
    }
    (!tags.is_empty()).then_some(Value::Object(tags))
}

/// Detail text page keys: `NAV_RESULT`, `NAV_CACHED_DATA` and, with
/// several pages, `NAV_STRING`, `NAV_TEXT`.
fn pages(params: &Map<String, Value>, row: &mut Map<String, Value>, request: &PageRequest<'_>) {
    let html = row
        .get("DETAIL_TEXT_TYPE")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("html"));
    let detail = row
        .get("DETAIL_TEXT")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let parts = split_pages(detail, html);
    let paged = flag(params, "DISPLAY_TOP_PAGER") || flag(params, "DISPLAY_BOTTOM_PAGER");
    if parts.len() < 2 || !paged {
        row.insert("NAV_RESULT".into(), json!(false));
        row.insert("NAV_CACHED_DATA".into(), Value::Null);
        return;
    }
    let title = text(params, "PAGER_TITLE");
    let result = nav::result(&nav::Nav {
        title: &title,
        show_always: false,
        record_count: parts.len() as u64,
        page_size: 1,
        page: nav::page_from_query(request.query),
        path: request.path,
        query: request.query,
    });
    let page = result["NavPageNomer"].as_u64().unwrap_or(1);
    let index = usize::try_from(page).unwrap_or(1).saturating_sub(1);
    let current = parts.get(index).copied().unwrap_or_default().to_owned();
    let html = nav::html(&result);
    row.insert("NAV_RESULT".into(), Value::Object(result));
    row.insert("NAV_CACHED_DATA".into(), Value::Null);
    row.insert("NAV_STRING".into(), json!(html));
    row.insert("NAV_TEXT".into(), json!(current));
}

pub async fn news_detail(
    db: &Db,
    project: &Project,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<Option<ComponentData>, WebError> {
    let params = normalize("news.detail", given);
    let target = target(db, project, &params).await?;
    let Some(filter) = element_filter(&params, target.id) else {
        return Ok(None);
    };
    let field_code = codes(&params, "FIELD_CODE");
    let property_code = codes(&params, "PROPERTY_CODE");
    let canonical = flag(&params, "SET_CANONICAL_URL");
    let base: Vec<&str> = BASE
        .iter()
        .copied()
        .filter(|k| canonical || *k != "CANONICAL_PAGE_URL")
        .collect();
    let select = select(&base, &field_code);
    let list = getlist::list(
        db,
        &ListParams {
            order: Some(json!({})),
            filter,
            nav: Some(json!({ "nTopCount": 1 })),
            select: select.clone(),
            template: true,
            ..ListParams::default()
        },
    )
    .await?;
    let Some(mut row) = list.rows.into_iter().next() else {
        return Ok(None);
    };
    let id = row
        .get("~ID")
        .and_then(Value::as_str)
        .and_then(|v| v.parse().ok());
    let Some(el) = elements::by_id(db, id.unwrap_or(0)).await? else {
        return Ok(None);
    };
    keep(&mut row, &select);
    if canonical {
        let base = project.config.site().base_url.trim_end_matches('/');
        let url = format!("{base}{}", el.url.as_deref().unwrap_or_default());
        super::put(&mut row, "CANONICAL_PAGE_URL", json!(url));
    }
    pages(&params, &mut row, request);
    let date_format = text(&params, "ACTIVE_DATE_FORMAT");
    let list_url = crate::site::list_url(project, target.index).unwrap_or_default();
    let meta_sources = ["BROWSER_TITLE", "META_KEYWORDS", "META_DESCRIPTION"]
        .iter()
        .any(|k| source(&params, k).is_some());
    let shape = Shape {
        schema: target.schema,
        iblock_id: target.id,
        field_code: &field_code,
        property_code: &property_code,
        date_format: &date_format,
        list_url: &list_url,
        properties: !property_code.is_empty() || meta_sources,
        detail: true,
    };
    let mut loader = Loader::new(db, project).await?;
    let mut item = build(&mut loader, &shape, row, &el).await?;
    let urls = UrlTemplates::new(&params);
    let url = urls.element(&mut loader, &el).await?;
    replace(&mut item, "DETAIL_PAGE_URL", url);
    replace(&mut item, "LIST_PAGE_URL", urls.list(&loader, target.id));

    let iblock = iblock::row(project, target.index, target.schema, target.id);
    item.insert("IBLOCK".into(), Value::Object(iblock));
    let path = match el.section_id {
        Some(id) if flag(&params, "ADD_SECTIONS_CHAIN") => {
            records::path(&mut loader, id, DETAIL_PATH, &urls).await?
        }
        _ => Vec::new(),
    };
    let section_url = path
        .last()
        .and_then(|s| s["~SECTION_PAGE_URL"].as_str())
        .unwrap_or_default()
        .to_owned();
    item.insert("SECTION".into(), json!({ "PATH": path }));
    item.insert("SECTION_URL".into(), json!(section_url));
    if let Some(tags) = meta_tags(&params, &item, &el.name) {
        item.insert("META_TAGS".into(), tags);
    }
    Ok(Some(ComponentData {
        result: Value::Object(item),
        params,
        page: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::split_pages;

    #[test]
    fn detail_text_pages() {
        // The separator is case-sensitive.
        assert_eq!(
            split_pages("a<BREAK />b<break />c", true),
            ["a", "b<break />c"]
        );
        assert_eq!(split_pages("a&lt;BREAK /&gt;b", false), ["a", "b"]);
        assert_eq!(split_pages("a<BREAK />b", false), ["a<BREAK />b"]);
        assert_eq!(split_pages("one", true), ["one"]);
    }
}
