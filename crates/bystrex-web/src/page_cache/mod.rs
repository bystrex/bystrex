//! The page cache (`[cache] pages = true`): repeated anonymous `GET` requests
//! are answered from memory, already compressed.
//!
//! Only requests without the site's own cookies and without `Authorization`
//! are cached, and only `200` answers without `Set-Cookie` and without
//! `Cache-Control: private` or `no-store`. A page is dropped when data it may
//! show changes (the database's change hooks), when the site files are
//! reloaded and after `ttl`. One render per address runs at a time; the other
//! requests for it wait and get the result. The layer sits inside the security
//! layer, so a blocked request never reaches it.

mod store;

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;

use crate::state::{AppState, Mode};
pub use store::PageCache;
use store::{Entry, Kind};

/// The answer header saying how the request was served.
pub const HEADER: &str = "x-bystrex-cache";
/// A larger page is not kept in memory.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// A longer address is not cached: it is not a page a link leads to.
const MAX_KEY: usize = 2048;
/// Paths served elsewhere or never shared.
const SKIP: &[&str] = &[
    "/api/", "/upload/", "/bitrix/", "/local/", "/healthz", "/metrics",
];
/// Cookie prefixes of the site: the visitor may see their own data.
const OWN_COOKIES: &[&str] = &["bystrex_", "bx_", "bitrix_"];

pub async fn layer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let config = state.site().await.project.config.cache.clone();
    if !config.pages || state.mode() != Mode::Serve {
        return next.run(request).await;
    }
    let Some(key) = key(&mut request) else {
        return next.run(request).await;
    };
    let cache = state.page_cache();
    let changes = state.db().changes();
    let now = cache.stamp(changes);
    if let Some(entry) = cache.get(&key, &now, config.ttl) {
        return serve(&entry, next, request).await;
    }
    let flight = cache.flight(&key);
    let _turn = flight.lock().await;
    let before = cache.stamp(changes);
    if let Some(entry) = cache.get(&key, &before, config.ttl) {
        return serve(&entry, next, request).await;
    }
    let response = next.run(request).await;
    if !shareable(response.headers()) || response.status() != StatusCode::OK {
        cache.put(key, before, &cache.stamp(changes), Kind::Pass);
        return marked(response, "pass");
    }
    let (parts, body) = response.into_parts();
    let body = match collect(body).await {
        Ok(bytes) => bytes,
        Err(body) => return marked(Response::from_parts(parts, body), "pass"),
    };
    let page = Kind::Page {
        status: parts.status,
        headers: parts.headers.clone(),
        body: body.clone(),
    };
    cache.put(key, before, &cache.stamp(changes), page);
    marked(Response::from_parts(parts, Body::from(body)), "miss")
}

async fn serve(entry: &Entry, next: Next, request: Request) -> Response {
    match &entry.kind {
        Kind::Page {
            status,
            headers,
            body,
        } => {
            let mut response = (*status, Body::from(body.clone())).into_response();
            *response.headers_mut() = headers.clone();
            marked(response, "hit")
        }
        Kind::Pass => marked(next.run(request).await, "pass"),
    }
}

fn marked(mut response: Response, how: &'static str) -> Response {
    response
        .headers_mut()
        .insert(HEADER, HeaderValue::from_static(how));
    response
}

/// The cache key of a request that may be cached; the accepted encoding is
/// reduced to the one the answer will use, so each variant is stored once.
fn key(request: &mut Request) -> Option<String> {
    if request.method() != Method::GET {
        return None;
    }
    let headers = request.headers();
    let path = request.uri().path();
    if SKIP.iter().any(|p| path.starts_with(p)) || headers.contains_key(header::AUTHORIZATION) {
        return None;
    }
    if has_own_cookie(headers) {
        return None;
    }
    let encoding = encoding(headers);
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    let htmx = headers.contains_key("hx-request");
    let target = request.uri().path_and_query().map_or(path, |p| p.as_str());
    let key = format!("{encoding}\n{htmx}\n{proto}\n{host}\n{target}");
    if key.len() > MAX_KEY {
        return None;
    }
    let headers = request.headers_mut();
    match encoding {
        "" => {
            headers.remove(header::ACCEPT_ENCODING);
        }
        chosen => {
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(chosen));
        }
    }
    Some(key)
}

fn encoding(headers: &HeaderMap) -> &'static str {
    let accepted: Vec<String> = headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|token| token.trim().to_ascii_lowercase())
        .filter(|token| !token.ends_with(";q=0") && !token.ends_with(";q=0.0"))
        .map(|token| {
            token
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
        .collect();
    if accepted.iter().any(|t| t == "br") {
        "br"
    } else if accepted.iter().any(|t| t == "gzip") {
        "gzip"
    } else {
        ""
    }
}

fn has_own_cookie(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .map(|pair| {
            pair.split('=')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
        })
        .any(|name| OWN_COOKIES.iter().any(|p| name.starts_with(p)))
}

/// An answer every anonymous visitor may get.
fn shareable(headers: &HeaderMap) -> bool {
    if headers.contains_key(header::SET_COOKIE) {
        return false;
    }
    let control = headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(",")
        .to_ascii_lowercase();
    if ["private", "no-store", "no-cache"]
        .iter()
        .any(|d| control.contains(d))
    {
        return false;
    }
    headers
        .get_all(header::VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|v| v.trim().to_ascii_lowercase())
        .all(|v| v == "accept-encoding" || v == "hx-request")
}

/// The whole body, or a body that streams it on when it is too large.
async fn collect(body: Body) -> Result<Bytes, Body> {
    let mut stream = body.into_data_stream();
    let mut buffer = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                tracing::error!(%error, "page cache: reading the answer");
                return Err(Body::from(buffer));
            }
        };
        buffer.extend_from_slice(&chunk);
        if buffer.len() > MAX_BODY {
            let head =
                futures_util::stream::once(
                    async move { Ok::<_, axum::Error>(Bytes::from(buffer)) },
                );
            return Err(Body::from_stream(head.chain(stream)));
        }
    }
    Ok(Bytes::from(buffer))
}

#[cfg(test)]
mod tests;
