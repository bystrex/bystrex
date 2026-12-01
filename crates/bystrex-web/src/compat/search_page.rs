//! `bx:search.page` is the search page over the Bystrex
//! index: `arResult` in the same shape as the previous system's search component.
//!
//! Differences: `arrFILTER_main` addresses do not narrow the page search; element
//! active dates are always checked; at most [`MAX_TAGS`] tags per
//! request; service parameters (`sessid`, `PHPSESSID`, navigation) do not
//! carry over to links; the tag chain's `TAG_NAME` is escaped.

use bystrex_core::compat::dates::DateTime;
use bystrex_core::compat::text::{escape_ex, escape_std};
use bystrex_core::Project;
use bystrex_db::{iblocks, Db};
use bystrex_search::query::QueryError;
use bystrex_search::{SearchFilter, SearchIndex, SearchRequest};
use serde_json::{json, Map, Value};

use super::search_items::{item, tags_chain, TagLinks};
use super::search_params::{self, Params};
use super::search_url::{urlencode, Query};
use super::{nav, php_map, put, ComponentData, PageRequest};
use crate::error::WebError;

/// No more tags from the request are taken into account.
pub const MAX_TAGS: usize = 20;

/// The date from the form if the field is enabled and the date is valid; otherwise empty.
fn date_param(params: &Params, query: &Query, key: &str) -> String {
    match query.get(key) {
        Some(v) if params.show_when && DateTime::parse_site(v).is_some() => v.to_owned(),
        _ => String::new(),
    }
}

/// Request tags: comma-separated, without empty ones and duplicates.
fn split_tags(tags: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if out.len() < MAX_TAGS && !out.iter().any(|t| t == tag) {
            out.push(tag.to_owned());
        }
    }
    out
}

/// The order of `arResult` keys, as the component fills them.
const ORDER: &[&str] = &[
    "DROPDOWN",
    "REQUEST",
    "URL",
    "ORIGINAL_QUERY_URL",
    "FOLDER_PATH",
    "ERROR_CODE",
    "ERROR_TEXT",
    "SEARCH",
    "NAV_STRING",
    "NAV_CACHED_DATA",
    "NAV_RESULT",
    "TAGS_CHAIN",
];

fn in_order(mut map: Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for key in ORDER {
        if let Some(value) = map.remove(*key) {
            out.insert((*key).to_owned(), value);
        }
    }
    out.extend(map);
    out
}

pub async fn search_page(
    db: &Db,
    project: &Project,
    index: Option<&SearchIndex>,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<ComponentData, WebError> {
    let params = Params::parse(given);
    let query = Query::parse(request.query);
    let tags = query.get("tags").map(|t| t.trim().to_owned());
    let q = query.get("q").map(|t| t.trim().to_owned());
    let from = date_param(&params, &query, "from");
    let to = date_param(&params, &query, "to");
    let place = match query.get("where") {
        Some(w) if params.show_where => w.trim().to_owned(),
        _ => String::new(),
    };
    let how = match query.get("how").map(str::trim) {
        Some("d") => "d",
        Some("r") => "",
        _ if params.default_by_date => "d",
        _ => "",
    };
    let spell = query.has("spell");

    let mut req = Map::new();
    req.insert("HOW".into(), json!(how));
    put(&mut req, "FROM", json!(from));
    put(&mut req, "TO", json!(to));
    let mut original = None;
    let text = match &q {
        None => {
            put(&mut req, "QUERY", json!(false));
            String::new()
        }
        Some(q) => {
            let converted = (params.guess_layout && !spell)
                .then(|| bystrex_search::guess_layout(q))
                .flatten();
            if let Some(converted) = &converted {
                put(&mut req, "ORIGINAL_QUERY", json!(q));
                original = Some(q.clone());
                put(&mut req, "QUERY", json!(converted));
            } else {
                put(&mut req, "QUERY", json!(q));
            }
            converted.unwrap_or_else(|| q.clone())
        }
    };
    let selected = tags.as_deref().map(split_tags).unwrap_or_default();
    let tags_map: Map<String, Value> = selected.iter().map(|t| (t.clone(), json!(t))).collect();
    put(&mut req, "TAGS_ARRAY", php_map(tags_map));
    match &tags {
        Some(_) => put(&mut req, "TAGS", json!(selected.join(","))),
        None => put(&mut req, "TAGS", json!(false)),
    }
    req.insert("WHERE".into(), json!(escape_std(&place)));

    let path = request.path;
    let tags_part = tags
        .as_deref()
        .map(|t| format!("&amp;tags={}", urlencode(t)))
        .unwrap_or_default();
    let mut result = Map::new();
    result.insert(
        "URL".into(),
        json!(format!(
            "{}?q={}{}&amp;where={}{tags_part}",
            escape_std(path),
            urlencode(q.as_deref().unwrap_or_default()),
            if spell { "&amp;spell=1" } else { "" },
            urlencode(&place),
        )),
    );
    if let Some(original) = &original {
        let mut url = format!(
            "{}?q={}&amp;spell=1&amp;where={}",
            escape_std(path),
            urlencode(original),
            urlencode(&escape_std(&place))
        );
        if how == "d" {
            url.push_str("&amp;how=d");
        }
        for (key, value) in [("from", &from), ("to", &to)] {
            if !value.is_empty() {
                url.push_str(&format!("&amp;{key}={}", urlencode(value)));
            }
        }
        url.push_str(&tags_part);
        result.insert("ORIGINAL_QUERY_URL".into(), json!(url));
    }
    result.insert(
        "DROPDOWN".into(),
        search_params::dropdown(project, &params.arr_where),
    );

    let rows = iblocks::list(db).await?;
    let blocks = search_params::iblocks(project, &rows);
    let scope = search_params::filter_scope(given, &blocks);
    let offset = i64::from(project.config.site().utc_offset());
    let moment = |d: &str| DateTime::parse_site(d).map(|d| d.unix() - offset);
    let filter = SearchFilter {
        scope: search_params::narrow(scope, &place, &blocks),
        tags: selected.clone(),
        changed_from: moment(&from),
        changed_to: moment(&to),
    };
    let size = params.page_size;
    let mut page = nav::page_from_query(request.query);
    let run = |page: u64| -> Result<bystrex_search::SearchResult, WebError> {
        let Some(index) = index else {
            return Ok(bystrex_search::SearchResult {
                hits: Vec::new(),
                total: 0,
                error: None,
            });
        };
        index
            .search(&SearchRequest {
                text: &text,
                offset: usize::try_from((page - 1).saturating_mul(size)).unwrap_or(usize::MAX),
                limit: usize::try_from(size).unwrap_or(50),
                now: bystrex_search::now(),
                by_date: how == "d",
                filter: &filter,
            })
            .map_err(|e| WebError::Request(e.to_string()))
    };
    let empty = text.trim().is_empty() && filter.tags.is_empty();
    let mut found = match empty {
        true => bystrex_search::SearchResult {
            hits: Vec::new(),
            total: 0,
            error: Some(QueryError::Empty),
        },
        false => run(page)?,
    };
    // A page past the end of the selection is the last one, as in navigation.
    let pages = found.total.div_ceil(size.max(1));
    if found.error.is_none() && page > pages && pages > 0 {
        page = pages;
        found = run(page)?;
    }
    let (code, message) = found
        .error
        .as_ref()
        .map_or((0, String::new()), |e| (e.code(), e.to_string()));
    result.insert("ERROR_CODE".into(), json!(code));
    result.insert("ERROR_TEXT".into(), json!(message));

    let rest = query.rest(&["tags"]);
    let links = TagLinks {
        path,
        rest: &rest,
        selected: &selected,
        inherit: params.tags_inherit,
    };
    let items: Vec<Value> = found
        .hits
        .iter()
        .map(|hit| item(project, &blocks, hit, &links))
        .collect();
    result.insert("SEARCH".into(), Value::Array(items));
    if code == 0 {
        let nav = nav::result(&nav::Nav {
            title: &escape_ex(&params.pager_title),
            show_always: params.pager_show_always,
            record_count: found.total,
            page_size: size,
            page,
            path,
            query: request.query,
        });
        result.insert("NAV_STRING".into(), json!(nav::html(&nav)));
        result.insert("NAV_CACHED_DATA".into(), Value::Null);
        result.insert("NAV_RESULT".into(), Value::Object(nav));
    }
    result.insert("TAGS_CHAIN".into(), tags_chain(&links));
    result.insert("REQUEST".into(), Value::Object(req));
    // The block substitutes the template folder; the key's position is as in the component.
    result.insert("FOLDER_PATH".into(), json!(""));
    Ok(ComponentData {
        result: Value::Object(in_order(result)),
        params: params.view(given),
        page: None,
    })
}

/// A trial render without a database and index: an empty query.
pub fn offline(given: &Map<String, Value>) -> ComponentData {
    let params = Params::parse(given);
    let mut req = Map::new();
    req.insert("HOW".into(), json!(""));
    for key in ["FROM", "TO"] {
        put(&mut req, key, json!(""));
    }
    put(&mut req, "QUERY", json!(false));
    put(&mut req, "TAGS_ARRAY", json!([]));
    put(&mut req, "TAGS", json!(false));
    req.insert("WHERE".into(), json!(""));
    let result = json!({
        "REQUEST": req,
        "URL": "",
        "DROPDOWN": [],
        "ERROR_CODE": QueryError::Empty.code(),
        "ERROR_TEXT": QueryError::Empty.to_string(),
        "SEARCH": [],
        "TAGS_CHAIN": [],
    });
    ComponentData {
        result,
        params: params.view(given),
        page: None,
    }
}
