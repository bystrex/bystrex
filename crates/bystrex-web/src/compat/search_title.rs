//! `bx:search.title` is instant title search
//! over the Bystrex index suggestion: `arResult` in the same shape as the
//! previous system's suggestion component.
//!
//! Without a query the template gets the form (`CATEGORIES` empty, `FORM_ACTION`).
//! A suggestion request is a POST with `ajax_call=y` to the same page: the response is
//! only the `ajax` template of the block whose `INPUT_ID` matched (or the first one if
//! `INPUT_ID` is not given).
//!
//! Differences: element active dates are always checked; the "others" link
//! leads to a search without the category filter; at most
//! [`MAX_CATEGORIES`] categories, at most [`MAX_TOP`] items per category;
//! "others" (`SHOW_OTHERS`) are hits outside all categories among the first
//! suggestion candidates.

use bystrex_core::compat::text::{escape_ex, escape_std};
use bystrex_core::Project;
use bystrex_db::{iblocks, Db};
use bystrex_search::{DocKind, Scope, SearchFilter, SearchIndex, SuggestRequest, Suggestion};
use serde_json::{json, Map, Value};

use super::params::text;
use super::search_params::{self, list, Iblock};
use super::search_url::{urlencode, Query};
use super::template_params::php_int;
use super::{php_map, ComponentData, PageRequest};
use crate::error::WebError;

/// No more categories are examined.
pub const MAX_CATEGORIES: i64 = 20;
/// No more items per category are shown.
pub const MAX_TOP: i64 = 50;
/// A longer query is truncated.
const MAX_QUERY: usize = 200;

/// The default results page.
const DEFAULT_PAGE: &str = "#SITE_DIR#search/index.php";

/// What the suggestion request sent.
struct Ajax {
    /// The request came to this block.
    mine: bool,
    /// Text from the form (`q` only from POST), without leading spaces.
    query: String,
    /// Minimum word length for prefix search (`l`).
    min_word: usize,
}

fn ajax(given: &Map<String, Value>, request: &PageRequest<'_>) -> Ajax {
    let get = Query::parse(request.query);
    let post = Query::parse(request.post);
    // `$_REQUEST`: the form value overrides the address.
    let var = |key: &str| post.get(key).or_else(|| get.get(key));
    let input = text(given, "INPUT_ID");
    let mine = var("ajax_call") == Some("y") && var("INPUT_ID").is_none_or(|id| id == input);
    let query: String = post
        .get("q")
        .unwrap_or_default()
        .trim_start()
        .chars()
        .take(MAX_QUERY)
        .collect();
    let min_word = var("l")
        .map(|l| php_int(&json!(l)))
        .filter(|l| *l > 0)
        .and_then(|l| usize::try_from(l).ok())
        .unwrap_or(1);
    Ajax {
        mine,
        query,
        min_word,
    }
}

/// `#SITE_DIR#` in the address is the site folder.
fn site_page(project: &Project, page: &str) -> String {
    let dir = format!("{}/", project.config.site().site_dir.trim_end_matches('/'));
    page.replace("#SITE_DIR#", &dir)
}

/// The page address with the `q` parameter.
fn with_query(page: &str, query: &str) -> String {
    let sep = if page.contains('?') { '&' } else { '?' };
    format!("{page}{sep}q={}", urlencode(query))
}

/// Query words in upper case and the position of the first occurrence (in characters).
fn phrase(query: &str) -> Value {
    let upper: String = query
        .to_uppercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let mut out = Map::new();
    for word in upper.split(' ').filter(|w| !w.is_empty()) {
        let word: String = word.chars().take(100).collect();
        if out.contains_key(&word) {
            continue;
        }
        let at = upper
            .find(&word)
            .map_or(0, |byte| upper[..byte].chars().count());
        out.insert(word, json!(at));
    }
    php_map(out)
}

/// The title with matching parts in `<b>`; the rest as `htmlspecialcharsEx`.
fn name_html(s: &Suggestion) -> String {
    let mut html = String::with_capacity(s.title.len() + 16);
    let mut at = 0;
    for (from, to) in &s.marks {
        let (Some(before), Some(mark)) = (s.title.get(at..*from), s.title.get(*from..*to)) else {
            continue;
        };
        html.push_str(&escape_ex(before));
        html.push_str("<b>");
        html.push_str(&escape_ex(mark));
        html.push_str("</b>");
        at = *to;
    }
    html.push_str(&escape_ex(s.title.get(at..).unwrap_or_default()));
    html
}

fn item(project: &Project, iblocks: &[Iblock], s: &Suggestion) -> Value {
    let (module, item_id, param1, param2) = match s.kind {
        DocKind::Page => (
            "main",
            format!("{}|{}", project.config.site().id, s.url),
            String::new(),
            String::new(),
        ),
        _ => {
            let iblock = iblocks.iter().find(|i| i.code == s.iblock);
            (
                "iblock",
                s.id.to_string(),
                iblock.map(|i| i.type_id.clone()).unwrap_or_default(),
                iblock.map(|i| i.id.to_string()).unwrap_or_default(),
            )
        }
    };
    json!({
        "NAME": name_html(s),
        "URL": escape_std(&s.url),
        "MODULE_ID": module,
        "PARAM1": param1,
        "PARAM2": param2,
        "ITEM_ID": item_id,
    })
}

/// The document falls into the scope.
fn within(scope: &Scope, s: &Suggestion) -> bool {
    match s.kind {
        DocKind::Page => scope.pages,
        _ => scope.iblocks.contains(&s.iblock),
    }
}

/// Category `CATEGORY_<i>`: name and scope; `None` means it is skipped.
fn category(
    given: &Map<String, Value>,
    i: i64,
    blocks: &[Iblock],
) -> Option<(String, Option<Scope>)> {
    let key = format!("CATEGORY_{i}");
    let modules = list(given, &key);
    let custom = match given.get(&key) {
        Some(Value::Array(_)) => modules.iter().all(|m| m.starts_with("custom_")),
        _ => modules.first().is_some_and(|m| m.starts_with("custom_")),
    };
    if custom {
        return None;
    }
    let mut title = text(given, &format!("{key}_TITLE")).trim().to_owned();
    if title.is_empty() {
        title = modules.join(", ").trim().to_owned();
    }
    // An empty string and "0" are empty for the previous system.
    if title.is_empty() || title == "0" {
        return None;
    }
    Some((title, search_params::scope_of(given, &key, blocks)))
}

pub async fn search_title(
    db: &Db,
    project: &Project,
    index: Option<&SearchIndex>,
    given: &Map<String, Value>,
    request: &PageRequest<'_>,
) -> Result<ComponentData, WebError> {
    let mut page = text(given, "PAGE");
    if page.is_empty() {
        page = DEFAULT_PAGE.to_owned();
    }
    let action = site_page(project, &page);
    let call = ajax(given, request);
    let mut params = Map::new();
    for (key, raw) in given {
        params.insert(key.clone(), super::escape_deep(raw));
        params.insert(format!("~{key}"), raw.clone());
    }
    super::put(&mut params, "PAGE", json!(page));

    let mut result = Map::new();
    let mut categories = Map::new();
    let searching = call.mine && !call.query.is_empty();
    if searching {
        let guess = text(given, "USE_LANGUAGE_GUESS") != "N";
        let alt = guess
            .then(|| bystrex_search::guess_layout(&call.query))
            .flatten()
            .unwrap_or_default();
        result.insert("alt_query".into(), json!(alt));
        result.insert("query".into(), json!(call.query));
        result.insert("phrase".into(), phrase(&call.query));
        let wanted = if alt.is_empty() { &call.query } else { &alt };
        let num = given.get("NUM_CATEGORIES").map_or(0, php_int);
        let num = if num <= 0 { 1 } else { num.min(MAX_CATEGORIES) };
        let top = given.get("TOP_COUNT").map_or(0, php_int);
        let top = if top <= 0 { 5 } else { top.min(MAX_TOP) };
        params.insert("NUM_CATEGORIES".into(), json!(num));
        params.insert("TOP_COUNT".into(), json!(top));
        let top = usize::try_from(top).unwrap_or(5);
        let rows = iblocks::list(db).await?;
        let blocks = search_params::iblocks(project, &rows);
        let suggest = |scope: Option<Scope>, limit: usize| -> Result<Vec<Suggestion>, WebError> {
            let Some(index) = index else {
                return Ok(Vec::new());
            };
            let filter = SearchFilter {
                scope,
                ..SearchFilter::default()
            };
            index
                .suggest(&SuggestRequest {
                    text: wanted,
                    min_prefix: call.min_word,
                    limit,
                    now: bystrex_search::now(),
                    by_date: text(given, "ORDER") != "rank",
                    filter: &filter,
                })
                .map_err(|e| WebError::Request(e.to_string()))
        };
        let mut scopes = Vec::new();
        for i in 0..num {
            let Some((title, scope)) = category(given, i, &blocks) else {
                continue;
            };
            scopes.push(scope.clone());
            let found = suggest(scope, top + 1)?;
            if found.is_empty() {
                continue;
            }
            let mut items: Vec<Value> = found
                .iter()
                .take(top)
                .map(|s| item(project, &blocks, s))
                .collect();
            if found.len() > top {
                items.push(json!({
                    "NAME": "other",
                    "URL": escape_ex(&with_query(&action, wanted)),
                    "TYPE": "all",
                }));
            }
            categories.insert(
                i.to_string(),
                json!({ "TITLE": escape_std(&title), "ITEMS": items }),
            );
        }
        if text(given, "SHOW_OTHERS") == "Y" {
            // Outside all categories: a category without a scope covers everything.
            let found = suggest(None, top * (scopes.len() + 1) + 1)?;
            let items: Vec<Value> = found
                .iter()
                .filter(|s| {
                    !scopes
                        .iter()
                        .any(|scope| scope.as_ref().is_none_or(|scope| within(scope, s)))
                })
                .take(top)
                .map(|s| item(project, &blocks, s))
                .collect();
            if !items.is_empty() {
                let title = escape_std(&text(given, "CATEGORY_OTHERS_TITLE"));
                categories.insert("others".into(), json!({ "TITLE": title, "ITEMS": items }));
            }
        }
        if !categories.is_empty() {
            let all = json!({
                "TITLE": "",
                "ITEMS": [{ "NAME": "Все результаты", "URL": with_query(&action, wanted) }],
            });
            categories.insert("all".into(), all);
        }
    }
    let exists = categories
        .values()
        .any(|c| c["ITEMS"].as_array().is_some_and(|items| !items.is_empty()));
    let mut out = Map::new();
    out.insert("CATEGORIES".into(), php_map(categories));
    out.extend(result);
    if searching {
        out.insert("CATEGORIES_ITEMS_EXISTS".into(), json!(exists));
    }
    out.insert("FORM_ACTION".into(), json!(escape_std(&action)));
    Ok(ComponentData {
        result: Value::Object(out),
        params,
        // The suggestion response is only the `ajax` template; an empty query gives an empty response.
        page: call
            .mine
            .then(|| if searching { "ajax" } else { "" }.to_owned()),
    })
}

/// A trial render without a database and index: the form without a suggestion.
pub fn offline(given: &Map<String, Value>) -> ComponentData {
    let mut params = Map::new();
    for (key, raw) in given {
        params.insert(key.clone(), super::escape_deep(raw));
        params.insert(format!("~{key}"), raw.clone());
    }
    let page = match text(given, "PAGE") {
        p if p.is_empty() => DEFAULT_PAGE.to_owned(),
        p => p,
    };
    let action = escape_std(&page.replace("#SITE_DIR#", "/"));
    ComponentData {
        result: json!({ "CATEGORIES": [], "FORM_ACTION": action }),
        params,
        page: None,
    }
}
