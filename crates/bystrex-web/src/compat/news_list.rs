//! `news.list`: the infoblock element list.

use std::collections::HashMap;

use bystrex_core::Project;
use bystrex_db::getlist::{self, ListParams};
use bystrex_db::{elements, sections, Db};
use serde_json::{json, Map, Value};

use super::item::{build, Shape};
use super::loader::Loader;
use super::params::{codes, flag, int, normalize, text};
use super::records::{self, LIST_PATH};
use super::urls::{replace, UrlTemplates};
use super::{iblock, nav, target, ComponentData, PageRequest};
use crate::error::WebError;

/// Element row fields in the list after those selected in `FIELD_CODE`.
const BASE: &[&str] = &[
    "ID",
    "IBLOCK_ID",
    "IBLOCK_SECTION_ID",
    "NAME",
    "ACTIVE_FROM",
    "TIMESTAMP_X",
    "DETAIL_PAGE_URL",
    "LIST_PAGE_URL",
    "DETAIL_TEXT",
    "DETAIL_TEXT_TYPE",
    "PREVIEW_TEXT",
    "PREVIEW_TEXT_TYPE",
    "PREVIEW_PICTURE",
    "LANG_DIR",
    "CODE",
    "EXTERNAL_ID",
    "IBLOCK_TYPE_ID",
    "IBLOCK_CODE",
    "IBLOCK_EXTERNAL_ID",
    "LID",
];

/// No more elements per page are returned: protection against dumping the whole database.
pub const MAX_PAGE: i64 = 500;

/// Selection fields: `FIELD_CODE` first, then the base ones; duplicates are skipped.
pub(crate) fn select(base: &[&str], field_code: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in field_code
        .iter()
        .map(String::as_str)
        .chain(base.iter().copied())
    {
        if !out.iter().any(|k| k == key) {
            out.push(key.to_owned());
        }
    }
    out
}

/// Keeps only the selected fields in the row: the selection also adds sort fields.
pub(crate) fn keep(row: &mut Map<String, Value>, select: &[String]) {
    row.retain(|k, _| select.iter().any(|s| s == k.trim_start_matches('~')));
}

fn order(params: &Map<String, Value>) -> Value {
    let mut order = Map::new();
    for (by, dir) in [("SORT_BY1", "SORT_ORDER1"), ("SORT_BY2", "SORT_ORDER2")] {
        let by = text(params, by).to_ascii_uppercase();
        let dir = text(params, dir).to_ascii_uppercase();
        let dir = if dir == "ASC" { "ASC" } else { "DESC" };
        if !by.is_empty() && !order.contains_key(&by) {
            order.insert(by, json!(dir));
        }
    }
    order.entry("ID").or_insert(json!("DESC"));
    Value::Object(order)
}

/// The section from `PARENT_SECTION` or `PARENT_SECTION_CODE`.
async fn parent_section(
    db: &Db,
    iblock_id: i64,
    params: &Map<String, Value>,
) -> Result<Option<i64>, WebError> {
    if let Some(id) = int(params, "PARENT_SECTION").filter(|id| *id > 0) {
        return Ok(Some(id));
    }
    let code = text(params, "PARENT_SECTION_CODE");
    if code.is_empty() {
        return Ok(None);
    }
    let tree = sections::tree(db, iblock_id).await?;
    Ok(tree
        .into_iter()
        .find(|(s, _)| s.code == code)
        .map(|(s, _)| s.id))
}

pub async fn news_list(
    db: &Db,
    project: &Project,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<ComponentData, WebError> {
    let params = normalize("news.list", given);
    let target = target(db, project, &params).await?;
    let mut filter = Map::new();
    filter.insert("IBLOCK_ID".into(), json!(target.id));
    filter.insert("ACTIVE".into(), json!("Y"));
    if flag(&params, "CHECK_DATES") {
        filter.insert("ACTIVE_DATE".into(), json!("Y"));
    }
    let section = parent_section(db, target.id, &params).await?;
    if let Some(id) = section {
        filter.insert("SECTION_ID".into(), json!(id));
        let sub = if flag(&params, "INCLUDE_SUBSECTIONS") {
            "Y"
        } else {
            "N"
        };
        filter.insert("INCLUDE_SUBSECTIONS".into(), json!(sub));
    }
    if let Some(Value::Object(extra)) = given.get("FILTER") {
        filter.extend(extra.clone());
    }
    let size = int(&params, "NEWS_COUNT").unwrap_or(20).clamp(1, MAX_PAGE);
    let page = nav::page_from_query(request.query);
    let field_code = codes(&params, "FIELD_CODE");
    let property_code = codes(&params, "PROPERTY_CODE");
    let select = select(BASE, &field_code);
    let list = getlist::list(
        db,
        &ListParams {
            order: Some(order(&params)),
            filter,
            nav: Some(json!({ "nPageSize": size, "iNumPage": page })),
            select: select.clone(),
            template: true,
            ..ListParams::default()
        },
    )
    .await?;
    let ids: Vec<i64> = list
        .rows
        .iter()
        .filter_map(|r| r.get("~ID").and_then(Value::as_str)?.parse().ok())
        .collect();
    let mut rows: HashMap<i64, _> = elements::by_ids(db, &ids)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let date_format = text(&params, "ACTIVE_DATE_FORMAT");
    let list_url = crate::site::list_url(project, target.index).unwrap_or_default();
    let shape = Shape {
        schema: target.schema,
        iblock_id: target.id,
        field_code: &field_code,
        property_code: &property_code,
        date_format: &date_format,
        list_url: &list_url,
        properties: !property_code.is_empty(),
        detail: false,
    };
    let mut loader = Loader::new(db, project).await?;
    let urls = UrlTemplates::new(&params);
    let iblock_url = urls.list(&loader, target.id);
    let mut items = Vec::new();
    for (mut row, id) in list.rows.into_iter().zip(&ids) {
        let Some(el) = rows.remove(id) else {
            continue;
        };
        keep(&mut row, &select);
        let mut item = build(&mut loader, &shape, row, &el).await?;
        let url = urls.element(&mut loader, &el).await?;
        replace(&mut item, "DETAIL_PAGE_URL", url);
        replace(&mut item, "LIST_PAGE_URL", iblock_url.clone());
        items.push(Value::Object(item));
    }
    let nav_info = list.nav.unwrap_or(getlist::NavInfo {
        page_count: 1,
        page: Some(1),
        record_count: items.len() as u64,
        page_size: size.unsigned_abs(),
    });
    let title = text(&params, "PAGER_TITLE");
    let nav = nav::result(&nav::Nav {
        title: &title,
        show_always: flag(&params, "PAGER_SHOW_ALWAYS"),
        record_count: nav_info.record_count,
        page_size: nav_info.page_size,
        page: nav_info.page.unwrap_or(1),
        path: request.path,
        query: request.query,
    });
    let mut result = iblock::row(project, target.index, target.schema, target.id);
    result.insert("USER_HAVE_ACCESS".into(), json!(true));
    // The list section: its path and SEO values.
    let section = match section {
        Some(id) => {
            if let Some(s) = loader.chain(id).await?.last() {
                result.insert("IPROPERTY_VALUES".into(), records::section_seo(s));
            }
            json!({ "PATH": records::path(&mut loader, id, LIST_PATH, &urls).await? })
        }
        None => json!(false),
    };
    result.insert("SECTION".into(), section);
    result.insert("ITEMS".into(), Value::Array(items));
    result.insert("ELEMENTS".into(), json!(ids));
    result.insert("NAV_STRING".into(), json!(nav::html(&nav)));
    result.insert("NAV_CACHED_DATA".into(), Value::Null);
    result.insert("NAV_PARAM".into(), json!({}));
    result.insert("NAV_RESULT".into(), Value::Object(nav));
    Ok(ComponentData {
        result: Value::Object(result),
        params,
        page: None,
    })
}
