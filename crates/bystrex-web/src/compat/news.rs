//! The complex `news` component: the address selects
//! a template page (`news`, `section`, `detail`, `search`, `rss`,
//! `rss_section`), the template gets `arResult` `{FOLDER, URL_TEMPLATES,
//! VARIABLES, ALIASES}` and `arParams` with the component's defaults. The template
//! page itself calls `news.list` and `news.detail`.

use bystrex_core::Project;
use bystrex_db::getlist::{self, ListParams};
use bystrex_db::{sections, Db};
use serde_json::{json, Map, Value};

use super::news_route::{route, Route};
use super::{target, ComponentData, PageRequest};
use crate::error::WebError;

/// Parameter defaults of the complex component: template pages pass
/// them down, `news.list` and `news.detail` get them with their own prefixes.
const DEFAULTS: &[(&str, &str)] = &[
    ("IBLOCK_TYPE", "news"),
    ("SEF_MODE", "N"),
    ("SEF_FOLDER", ""),
    ("USE_SEARCH", "N"),
    ("USE_RSS", "N"),
    ("USE_RATING", "N"),
    ("USE_CATEGORIES", "N"),
    ("USE_REVIEW", "N"),
    ("USE_FILTER", "N"),
    ("USE_PERMISSIONS", "N"),
    ("NUM_NEWS", "20"),
    ("NUM_DAYS", "30"),
    ("YANDEX", "N"),
    ("SORT_BY1", "ACTIVE_FROM"),
    ("SORT_ORDER1", "DESC"),
    ("SORT_BY2", "SORT"),
    ("SORT_ORDER2", "ASC"),
    ("CHECK_DATES", "Y"),
    ("FILTER_NAME", "arrFilter"),
    ("SET_TITLE", "Y"),
    ("SET_BROWSER_TITLE", "Y"),
    ("SET_META_KEYWORDS", "Y"),
    ("SET_META_DESCRIPTION", "Y"),
    ("SET_LAST_MODIFIED", "N"),
    ("SET_STATUS_404", "N"),
    ("SHOW_404", "N"),
    ("MESSAGE_404", ""),
    ("FILE_404", ""),
    ("INCLUDE_IBLOCK_INTO_CHAIN", "Y"),
    ("ADD_SECTIONS_CHAIN", "Y"),
    ("ADD_ELEMENT_CHAIN", "N"),
    ("STRICT_SECTION_CHECK", "N"),
    ("HIDE_LINK_WHEN_NO_DETAIL", "N"),
    ("PREVIEW_TRUNCATE_LEN", ""),
    ("LIST_ACTIVE_DATE_FORMAT", "d.m.Y"),
    ("DETAIL_ACTIVE_DATE_FORMAT", "d.m.Y"),
    ("META_KEYWORDS", "-"),
    ("META_DESCRIPTION", "-"),
    ("BROWSER_TITLE", "-"),
    ("DISPLAY_DATE", "Y"),
    ("DISPLAY_NAME", "Y"),
    ("DISPLAY_PICTURE", "Y"),
    ("DISPLAY_PREVIEW_TEXT", "Y"),
    ("DISPLAY_PANEL", "N"),
    ("DISPLAY_TOP_PAGER", "N"),
    ("DISPLAY_BOTTOM_PAGER", "Y"),
    ("PAGER_TITLE", ""),
    ("PAGER_TEMPLATE", ""),
    ("PAGER_SHOW_ALWAYS", "N"),
    ("PAGER_SHOW_ALL", "N"),
    ("PAGER_DESC_NUMBERING", "N"),
    ("PAGER_DESC_NUMBERING_CACHE_TIME", "36000"),
    ("PAGER_BASE_LINK_ENABLE", "N"),
    ("PAGER_BASE_LINK", ""),
    ("PAGER_PARAMS_NAME", "arrPager"),
    ("DETAIL_DISPLAY_TOP_PAGER", "N"),
    ("DETAIL_DISPLAY_BOTTOM_PAGER", "Y"),
    ("DETAIL_PAGER_TITLE", ""),
    ("DETAIL_PAGER_TEMPLATE", ""),
    ("DETAIL_PAGER_SHOW_ALL", "N"),
    ("DETAIL_SET_CANONICAL_URL", "N"),
    ("CACHE_TYPE", "A"),
    ("CACHE_FILTER", "N"),
    ("CACHE_GROUPS", "Y"),
];

/// Code lists: empty by default.
const LISTS: &[&str] = &[
    "LIST_FIELD_CODE",
    "LIST_PROPERTY_CODE",
    "DETAIL_FIELD_CODE",
    "DETAIL_PROPERTY_CODE",
    "FILTER_FIELD_CODE",
    "FILTER_PROPERTY_CODE",
    "GROUP_PERMISSIONS",
];

fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

/// Parameters with defaults; keys are upper case.
pub fn normalize(given: &Map<String, Value>) -> Map<String, Value> {
    let mut params: Map<String, Value> = given
        .iter()
        .map(|(k, v)| (k.to_ascii_uppercase(), v.clone()))
        .collect();
    for (key, default) in DEFAULTS {
        if params.get(*key).is_none_or(empty) {
            params.insert((*key).to_owned(), json!(default));
        }
    }
    if params.get("NEWS_COUNT").is_none_or(empty) {
        params.insert("NEWS_COUNT".into(), json!(20));
    }
    if params.get("CACHE_TIME").is_none_or(empty) {
        params.insert("CACHE_TIME".into(), json!(36_000_000));
    }
    for key in LISTS {
        if params.get(*key).is_none_or(empty) {
            params.insert((*key).to_owned(), json!([]));
        }
    }
    params
}

/// Request parameters from the decoded query string.
fn pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (k.to_owned(), v.to_owned())
        })
        .collect()
}

/// Whether there is an active element or section for an address candidate; pages without
/// a record (`news`, `search`, `rss`) always exist.
async fn exists(
    db: &Db,
    iblock_id: i64,
    page: &str,
    vars: &Map<String, Value>,
) -> Result<bool, WebError> {
    let var = |k: &str| vars.get(k).and_then(Value::as_str).unwrap_or_default();
    if page == "detail" {
        let mut filter = Map::new();
        filter.insert("IBLOCK_ID".into(), json!(iblock_id));
        filter.insert("ACTIVE".into(), json!("Y"));
        match (var("ELEMENT_ID").parse::<i64>(), var("ELEMENT_CODE")) {
            (Ok(id), _) => filter.insert("ID".into(), json!(id)),
            (Err(_), code) if !code.is_empty() => filter.insert("=CODE".into(), json!(code)),
            _ => return Ok(false),
        };
        let list = getlist::list(
            db,
            &ListParams {
                filter,
                group: Some(Vec::new()),
                ..ListParams::default()
            },
        )
        .await?;
        return Ok(list.count.unwrap_or(0) > 0);
    }
    if !matches!(page, "section" | "rss_section") {
        return Ok(true);
    }
    let (id, code) = (var("SECTION_ID"), var("SECTION_CODE"));
    let tree = sections::tree(db, iblock_id).await?;
    Ok(tree.iter().any(|(s, _)| {
        s.active && (id.parse::<i64>().ok() == Some(s.id) || (!code.is_empty() && s.code == code))
    }))
}

/// Address parsing without a database (trial render): of several matching
/// templates the first is taken.
pub fn offline(given: &Map<String, Value>, request: &PageRequest<'_>) -> ComponentData {
    let params = normalize(given);
    let route = route(&params, request.path, &pairs(request.query));
    ComponentData {
        result: route.result(),
        params,
        page: route.page.map(str::to_owned),
    }
}

/// Complex component data. `page` is the template page; `None` means
/// the address in the component folder matched no template or its record
/// (element, section) does not exist.
pub async fn news(
    db: &Db,
    project: &Project,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<ComponentData, WebError> {
    let params = normalize(given);
    let mut route: Route = route(&params, request.path, &pairs(request.query));
    if !route.candidates.is_empty() {
        let iblock = target(db, project, &params).await?;
        let mut found = Vec::new();
        for (page, vars) in &route.candidates {
            found.push(exists(db, iblock.id, page, vars).await?);
        }
        route.settle(&found);
    }
    Ok(ComponentData {
        result: route.result(),
        params,
        page: route.page.map(str::to_owned),
    })
}
