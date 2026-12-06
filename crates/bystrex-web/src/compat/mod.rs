//! The template compatibility layer: `arResult`/`arParams` data in the same
//! shape as 1C-Bitrix's standard components. Examples are in
//! `fixtures/compat/template-data.json`; strings and dates are in
//! `bystrex_core::compat`.
//!
//! Components: `news.list`, `news.detail`, the complex `news` (address parsing in
//! `news_route`) and the `search.page` search page over the index. The title, meta tags and breadcrumb items set by
//! components are applied by `crate::component_effects`; there is no view counter.

mod display;
mod file;
mod iblock;
mod item;
mod loader;
pub mod nav;
mod news;
mod news_detail;
mod news_list;
pub mod news_route;
pub mod params;
mod props;
mod records;
mod search_items;
mod search_page;
mod search_params;
mod search_title;
mod search_url;
pub mod template_params;
mod urls;

use bystrex_core::compat::text::escape_ex;
use bystrex_core::schema::IblockSchema;
use bystrex_core::Project;
use bystrex_db::{iblocks, Db};
use serde_json::{Map, Value};

use crate::error::WebError;

pub use news::offline as news_offline;
pub use news_detail::news_detail;
pub use news_list::news_list;
pub use search_page::offline as search_offline;
pub use search_title::offline as search_title_offline;

/// Components for which `arResult` is built.
pub const COMPONENTS: &[&str] = &[
    "news",
    "news.list",
    "news.detail",
    "search.page",
    "search.title",
];

/// The request of the page the component is on.
pub struct PageRequest<'a> {
    /// The path without the query string.
    pub path: &'a str,
    /// The query string as received (without `?`).
    pub query: &'a str,
    /// The POST form body (`application/x-www-form-urlencoded`) as received;
    /// empty for GET. Only the `bx:search.title` suggestion request reads it.
    pub post: &'a str,
}

/// Component template data: `arResult` and `arParams`.
#[derive(Debug, Clone)]
pub struct ComponentData {
    pub result: Value,
    pub params: Map<String, Value>,
    /// The complex component's template page (`detail`, `section`, …);
    /// `None` for simple components and for an address that matched nothing.
    pub page: Option<String>,
}

/// Builds the data of component `name` from the call parameters.
/// `Ok(None)` means the record was not found (for `news.detail`).
pub async fn component(
    db: &Db,
    project: &Project,
    search: Option<&bystrex_search::SearchIndex>,
    name: &str,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<Option<ComponentData>, WebError> {
    // Navigation links are built from the request path: only a path on this site.
    let path = bystrex_core::urlmask::same_site_path(request.path);
    let request = PageRequest {
        path: &path,
        query: request.query,
        post: request.post,
    };
    let data = match name {
        "news.list" => news_list(db, project, given, &request).await.map(Some),
        "news.detail" => news_detail(db, project, given, &request).await,
        // Complex: parameters already have defaults, template pages pass them down.
        "news" => return news::news(db, project, given, &request).await.map(Some),
        // The component builds the parameters with `~` pairs itself: `arrFILTER` names keep their case.
        "search.page" => {
            return search_page::search_page(db, project, search, given, &request)
                .await
                .map(Some)
        }
        "search.title" => {
            return search_title::search_title(db, project, search, given, &request)
                .await
                .map(Some)
        }
        other => Err(WebError::Request(format!(
            "component \"{other}\" is not supported; available: {}",
            COMPONENTS.join(", ")
        ))),
    }?;
    // The template sees parameters after the component normalizes them.
    Ok(data.map(|mut data| {
        let found = (name == "news.detail")
            .then(|| data.result.get("ID").map(template_params::php_int))
            .flatten();
        data.params = template_params::view(name, given, &data.params, found);
        data
    }))
}

/// The value for `KEY`: strings escaped selectively, nested ones recursively.
pub(crate) fn escape_deep(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(escape_ex(s)),
        Value::Array(items) => Value::Array(items.iter().map(escape_deep).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), escape_deep(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The pair `KEY` (escaped) and `~KEY` (original).
pub(crate) fn put(map: &mut Map<String, Value>, key: &str, raw: Value) {
    map.insert(key.to_owned(), escape_deep(&raw));
    map.insert(format!("~{key}"), raw);
}

/// 1C-Bitrix returns an empty dictionary as an empty list `[]`.
pub(crate) fn php_map(map: Map<String, Value>) -> Value {
    if map.is_empty() {
        Value::Array(Vec::new())
    } else {
        Value::Object(map)
    }
}

/// The component's infoblock.
pub(crate) struct Target<'p> {
    pub index: usize,
    pub schema: &'p IblockSchema,
    pub id: i64,
}

/// The infoblock from `IBLOCK_ID` (number or code), `IBLOCK_CODE` or `IBLOCK`.
pub(crate) async fn target<'p>(
    db: &Db,
    project: &'p Project,
    params: &Map<String, Value>,
) -> Result<Target<'p>, WebError> {
    let given = ["IBLOCK_ID", "IBLOCK_CODE", "IBLOCK"]
        .iter()
        .map(|key| params::text(params, key))
        .find(|v| !v.is_empty())
        .ok_or_else(|| WebError::Request("IBLOCK_ID is not set".into()))?;
    let rows = iblocks::list(db).await?;
    let row = match given.parse::<i64>() {
        Ok(id) => rows.into_iter().find(|r| r.id == id),
        Err(_) => rows.into_iter().find(|r| r.code == given),
    }
    .ok_or_else(|| WebError::Request(format!("infoblock \"{given}\" not found")))?;
    let index = project
        .iblocks
        .iter()
        .position(|s| s.code() == row.code)
        .ok_or_else(|| {
            WebError::Request(format!("infoblock \"{given}\" is not described in schema/"))
        })?;
    Ok(Target {
        index,
        schema: &project.iblocks[index],
        id: row.id,
    })
}
