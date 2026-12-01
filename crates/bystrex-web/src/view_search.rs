//! The site search page: `search.url` from `bystrex.toml`, the query in the `q` parameter.

use axum::http::StatusCode;
use serde_json::{json, Value as Json};

use crate::render::Body;
use crate::site::Site;
use crate::view::{base_ctx, crumb, current, seo_ctx, RequestInfo, View};

/// A longer query is truncated.
const MAX_QUERY: usize = 200;

/// A query parameter by name.
fn param<'a>(req: &'a RequestInfo, name: &str) -> Option<&'a str> {
    req.params
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

fn encode(text: &str) -> String {
    percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// The search suggestion template; if the theme has none, the built-in one.
pub(crate) const SUGGEST_TEMPLATE: &str = "search.title.html";
/// The minimum last word length for prefix search, if `l` is not set.
const MIN_PREFIX: usize = 2;

pub(crate) fn search_view(site: &Site, req: &RequestInfo) -> View {
    if param(req, "ajax_call") == Some("y") {
        return suggest_view(site, req);
    }
    let config = &site.project.config.search;
    let typed: String = param(req, "q")
        .map(|v| v.trim().chars().take(MAX_QUERY).collect())
        .unwrap_or_default();
    // A query in another keyboard layout is converted; `spell` means search as typed.
    let converted = (config.detect_layout() && param(req, "spell").is_none())
        .then(|| bystrex_search::guess_layout(&typed))
        .flatten();
    let query = converted.clone().unwrap_or_else(|| typed.clone());
    let by_date = param(req, "how") == Some("d");
    let url = config.url.clone().unwrap_or_default();
    let page_size = config.page_size();
    let page = usize::try_from(req.page.max(1)).unwrap_or(1);
    let result = match &site.search {
        Some(index) if !query.is_empty() => index
            .search(&bystrex_search::SearchRequest {
                text: &query,
                offset: (page - 1) * page_size,
                limit: page_size,
                now: bystrex_search::now(),
                by_date,
                filter: &bystrex_search::SearchFilter::default(),
            })
            .map_err(|error| tracing::warn!(%error, "search failed"))
            .ok(),
        _ => None,
    };
    let (hits, total, error) = result.map_or((Vec::new(), 0, None), |r| {
        (r.hits, r.total, r.error.map(|e| e.to_string()))
    });
    let pages = usize::try_from(total)
        .unwrap_or(0)
        .div_ceil(page_size)
        .max(1);
    let how = if by_date { "&how=d" } else { "" };
    let encoded = encode(&query);
    let page_url = |n: usize| format!("{url}?q={encoded}{how}&page={n}");
    let typed_url = converted
        .as_ref()
        .map(|_| format!("{url}?q={}{how}&spell=1", encode(&typed)));

    let title = if query.is_empty() {
        "Search".to_owned()
    } else {
        format!("Search: {query}")
    };
    let mut ctx = base_ctx(site, req);
    ctx.insert(
        "search".into(),
        json!({
            "url": url,
            "query": query,
            "total": total,
            "hits": hits,
            "error": error,
            // The query was converted from another layout: the original and a "search as typed" link.
            "typed": converted.as_ref().map(|_| &typed),
            "typed_url": typed_url,
            "how": if by_date { "d" } else { "r" },
            "by_relevance_url": format!("{url}?q={encoded}"),
            "by_date_url": format!("{url}?q={encoded}&how=d"),
        }),
    );
    ctx.insert(
        "pagination".into(),
        json!({
            "page": page,
            "pages": pages,
            "total": total,
            "prev_url": (page > 1).then(|| page_url(page - 1)),
            "next_url": (page < pages).then(|| page_url(page + 1)),
        }),
    );
    ctx.insert(
        "breadcrumbs".into(),
        Json::Array(vec![crumb("Home", Some("/")), crumb("Search", None)]),
    );
    let mut seo = seo_ctx(current(site, req), &title, None, &title, Some(&url));
    seo["robots"] = json!("noindex, follow");
    ctx.insert("seo".into(), seo);
    View {
        body: Body::Template("search.html".to_owned()),
        ctx: Json::Object(ctx),
        status: StatusCode::OK,
        push_url: None,
    }
}

/// Search suggestion by names: an HTML fragment for the search field.
fn suggest_view(site: &Site, req: &RequestInfo) -> View {
    let config = &site.project.config.search;
    // A trailing space matters: the last word is then searched as a whole.
    let query: String = param(req, "q")
        .map(|v| v.trim_start().chars().take(MAX_QUERY).collect())
        .unwrap_or_default();
    let min_prefix = param(req, "l")
        .and_then(|l| l.parse().ok())
        .unwrap_or(MIN_PREFIX);
    let items = match &site.search {
        Some(index) if !query.trim().is_empty() => index
            .suggest(&bystrex_search::SuggestRequest {
                text: &query,
                min_prefix,
                limit: config.suggest_size(),
                now: bystrex_search::now(),
                by_date: param(req, "how") == Some("d"),
                filter: &bystrex_search::SearchFilter::default(),
            })
            .map_err(|error| tracing::warn!(%error, "search suggestion failed"))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let url = config.url.clone().unwrap_or_default();
    let mut ctx = base_ctx(site, req);
    ctx.insert(
        "suggest".into(),
        json!({
            "query": query.trim(),
            "input_id": param(req, "INPUT_ID").unwrap_or_default(),
            "items": items,
            "all_url": format!("{url}?q={}", encode(query.trim())),
        }),
    );
    View {
        body: Body::Template(SUGGEST_TEMPLATE.to_owned()),
        ctx: Json::Object(ctx),
        status: StatusCode::OK,
        push_url: None,
    }
}
