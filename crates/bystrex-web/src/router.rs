//! The router: system routes, static files, then the storefront.

use std::sync::Arc;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use bystrex_core::events::EventCtx;
use bystrex_core::layout;
use bystrex_core::urlmask::decode_path;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;

use crate::assets::Effects;
use crate::edit_area::{self, EditMode};
use crate::error_page;
use crate::forms::Outcome;
use crate::render::{render_block, render_page_with_effects};
use crate::resolve::{resolve, Target};
use crate::site::Site;
use crate::state::{AppState, Mode};
use crate::view::{self, RequestInfo, View};

pub const TIME_HEADER: &str = "x-bystrex-time-ms";

pub fn router(state: AppState) -> Router {
    let templates = Router::new()
        .route(
            &format!("/{{template}}/{}", crate::tailwind::FILE),
            get(crate::tailwind::serve),
        )
        .fallback_service(ServeDir::new(state.root().join(layout::TEMPLATES)))
        .layer(middleware::from_fn(crate::hardening::template_static));
    let upload = state.root().join("data").join("upload");
    let metrics_state = state.clone();
    let security_state = state.clone();
    let shop_state = state.clone();
    let cache_state = state.clone();
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/metrics", get(metrics))
        .route(crate::shop::NOTIFY_PATH, post(crate::shop::notify_route))
        .nest("/api", crate::api::router())
        .nest(&format!("/{}", layout::TEMPLATES), templates)
        .nest_service(
            "/upload",
            Router::new()
                .fallback_service(ServeDir::new(upload))
                .layer(middleware::from_fn(crate::hardening::upload)),
        )
        .fallback(site_handler)
        .with_state(state)
        .layer(middleware::from_fn_with_state(
            shop_state,
            crate::shop::layer,
        ))
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn_with_state(
            cache_state,
            crate::page_cache::layer,
        ))
        .layer(CatchPanicLayer::new())
        .layer(middleware::from_fn_with_state(
            security_state,
            crate::security::layer,
        ))
        .layer(middleware::from_fn_with_state(metrics_state, timing))
}

/// Measuring processing time: the `X-Bystrex-Time-Ms` header and metrics.
async fn timing(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let started = Instant::now();
    let mut response = next.run(request).await;
    let seconds = started.elapsed().as_secs_f64();
    state.metrics().observe(response.status().as_u16(), seconds);
    let ms = seconds * 1000.0;
    if let Ok(value) = HeaderValue::from_str(&format!("{ms:.3}")) {
        response.headers_mut().insert(TIME_HEADER, value);
    }
    response
}

/// `/metrics`: only if enabled in `[server] metrics`.
async fn metrics(State(state): State<AppState>) -> Response {
    let site = state.site().await;
    if !site.project.config.server.metrics {
        return error_page::plain(StatusCode::NOT_FOUND);
    }
    let db = state.db();
    let elements = match bystrex_db::iblocks::counts(db).await {
        Ok(counts) => counts.iter().map(|c| c.1).sum(),
        Err(error) => {
            tracing::error!(%error, "metrics: element count");
            -1
        }
    };
    let queue_pending = bystrex_db::queue::stats(db).await.map_or(-1, |s| s.0);
    let text = state.metrics().render(&crate::metrics::Gauges {
        elements,
        queue_pending,
    });
    (
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        text,
    )
        .into_response()
}

/// Characters encoded in the `Location` header (plus all non-ASCII).
const LOCATION: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`');

fn redirect(to: &str, code: u16) -> Response {
    let status = StatusCode::from_u16(code)
        .ok()
        .filter(StatusCode::is_redirection)
        .unwrap_or(StatusCode::MOVED_PERMANENTLY);
    let location = utf8_percent_encode(to, LOCATION).to_string();
    match HeaderValue::from_str(&location) {
        Ok(value) => (status, [(header::LOCATION, value)]).into_response(),
        Err(_) => error_page::plain(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// The list page number: `?page=2`, and also the legacy `PAGEN_1` parameter.
fn page_number(query: Option<&str>) -> u64 {
    query
        .into_iter()
        .flat_map(|q| q.split('&'))
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == "page" || *key == "PAGEN_1")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(1)
}

/// Query parameters, each decoded separately; `+` is a space (form encoding).
pub(crate) fn query_params(query: Option<&str>) -> Vec<(String, String)> {
    let decode = |s: &str| {
        percent_decode_str(&s.replace('+', " "))
            .decode_utf8_lossy()
            .into_owned()
    };
    query
        .into_iter()
        .flat_map(|q| q.split('&'))
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

/// A form POST to the search page: that is how a suggestion request arrives.
fn is_search_form(site: &Site, path: &str, headers: &HeaderMap) -> bool {
    let form = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
    form && site.project.config.search.url.as_deref() == Some(path)
}

/// A larger suggestion request body is not accepted.
const MAX_TITLE_SEARCH: usize = 8 * 1024;

/// A `bx:search.title` suggestion request: a small form with `ajax_call=y` in
/// the body or in the address. Read-only, so no form token is needed.
fn is_title_search(params: &[(String, String)], headers: &HeaderMap, body: &[u8]) -> bool {
    let form = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
    let text = String::from_utf8_lossy(body);
    let ajax = |pairs: &[(String, String)]| pairs.iter().any(|(k, v)| k == "ajax_call" && v == "y");
    form && body.len() <= MAX_TITLE_SEARCH && (ajax(params) || ajax(&query_params(Some(&text))))
}

/// The list template block HTMX replaces when the filter changes.
const RESULTS_BLOCK: &str = "results";

async fn site_handler(
    State(state): State<AppState>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
    ext: axum::http::Extensions,
    body: Bytes,
) -> Response {
    if method == Method::GET {
        if let Some(feed) = crate::yml::serve(&state, uri.path()).await {
            return feed;
        }
    }
    let site = state.site().await;
    let path = decode_path(uri.path());
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| uri.host());
    let mut request = RequestInfo {
        site: site.project.config.site_index(host, &path),
        path,
        query: uri.query().map(decode_path),
        params: query_params(uri.query()),
        page: page_number(uri.query()),
        post: None,
    };
    let mut form_state = crate::forms::page_state(&request.params);
    let visitor = ext.get::<crate::shop::Visitor>().cloned();
    let client_ip = ext.get::<crate::security::ClientIp>().and_then(|c| c.0);
    let mut order_form = None;
    if let Some(pairs) = (method == Method::POST)
        .then(|| crate::shop::posted(&headers, &body))
        .flatten()
    {
        let (path, ip) = (&request.path, client_ip);
        match crate::shop::handle(&state, path, &headers, ip, visitor.as_ref(), &pairs).await {
            Ok(response) => return response,
            Err(form) => order_form = Some(form),
        }
    }
    if order_form.is_some() {
        // A refused checkout: the page is shown again with the form state.
    } else if method == Method::POST && is_search_form(&site, &request.path, &headers) {
        // The Bitrix search suggestion sends a POST form request to the search page.
        let form = String::from_utf8_lossy(&body);
        request.params.extend(query_params(Some(&form)));
    } else if method == Method::POST && is_title_search(&request.params, &headers, &body) {
        // The `bx:search.title` suggestion: a POST form to the page where the block is.
        request.post = Some(String::from_utf8_lossy(&body).into_owned());
    } else if let Some(pairs) = (method == Method::POST)
        .then(|| crate::forms::posted(&site, &headers, &body))
        .flatten()
    {
        // A web form is submitted to the page where it is placed.
        let ip = client_ip;
        match crate::forms::submit(&state, &site, &request.path, &headers, ip, &pairs).await {
            Outcome::Redirect(to) => return redirect(&to, 303),
            Outcome::Rejected(reason) => return error_page::message(StatusCode::FORBIDDEN, reason),
            Outcome::Invalid(data) => form_state = Some(data),
        }
    } else if method != Method::GET && method != Method::HEAD {
        return error_page::plain(StatusCode::METHOD_NOT_ALLOWED);
    }
    let htmx = headers.contains_key("hx-request");
    let db_error = |error: bystrex_db::DbError| {
        tracing::error!(%error, path = %request.path, "database error while handling the request");
        match state.mode() {
            Mode::Dev => error_page::message(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
            Mode::Serve => error_page::plain(StatusCode::INTERNAL_SERVER_ERROR),
        }
    };

    let target = match resolve(&site, state.db(), &request.path, request.query.as_deref()).await {
        Ok(target) => target,
        Err(error) => return db_error(error),
    };
    // A filter form without HTMX: to the canonical selection address.
    if let Target::Filter(filter) = &target {
        if filter.from_query && !htmx {
            return redirect(&filter.canonical, 302);
        }
    }
    let view = match target {
        Target::Redirect { to, code } => return redirect(&to, code),
        Target::NotFound => view::not_found(&site, &request),
        target => match view::build(&site, state.db(), target, &request).await {
            Ok(view) => view,
            Err(error) => return db_error(error),
        },
    };

    // The synchronous path: a handler may change data, cancel the page or redirect.
    let event = state
        .bus()
        .emit_sync("before:page.render", EventCtx::new(view.ctx))
        .await;
    if let Some(to) = &event.redirect {
        return redirect(to, 302);
    }
    if let Some(reason) = &event.cancelled {
        return error_page::message(StatusCode::FORBIDDEN, reason);
    }
    let mut ctx = event.data;
    if let (Some(_), Some(map)) = (ext.get::<EditMode>(), ctx.as_object_mut()) {
        map.insert(edit_area::CTX_KEY.to_owned(), true.into());
    }
    if let (Some(data), Some(map)) = (form_state, ctx.as_object_mut()) {
        map.insert(crate::forms::CTX_KEY.to_owned(), data);
    }
    if let (Some(visitor), Some(map)) = (&visitor, ctx.as_object_mut()) {
        if let Err(error) = crate::shop::page_vars(
            state.db(),
            visitor,
            &request.params,
            order_form,
            &site.project.config,
            map,
        )
        .await
        {
            return db_error(error);
        }
    }
    let view = View { ctx, ..view };

    let status = view.status;
    let url = request.path.clone();
    let push_url = view.push_url.clone();
    let fragment = htmx && push_url.is_some();
    // The request's site template: by the `[[site.template_rule]]` conditions, otherwise the main one.
    let template = site
        .project
        .config
        .site_at(request.site)
        .template_for(&request.path, &request.params)
        .to_owned();
    let rendered = tokio::task::spawn_blocking(move || {
        let env = site.env_of(&template);
        let dir = bystrex_core::layout::template_dir(&template);
        let block = fragment
            .then(|| render_block(env, &dir, &view.body, RESULTS_BLOCK, &view.ctx))
            .flatten()
            .map(|r| r.map(|html| (html, Effects::default())));
        let result = block.unwrap_or_else(|| {
            render_page_with_effects(env, &site.project, &dir, &view.body, &view.ctx)
        });
        (result, site, template)
    })
    .await;
    match rendered {
        // A detail page not found with `SHOW_404="Y"`: the site's 404 page.
        // A `bx:search.title` suggestion response is a fragment without a page.
        Ok((Ok((html, effects)), _, _)) if effects.restart => {
            let mut response = error_page::html(StatusCode::OK, html);
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        Ok((Ok((_, effects)), site, template)) if effects.show_404 => {
            not_found_page(site, template, &request).await
        }
        Ok((Ok((html, effects)), _, _)) => {
            let status = if effects.not_found {
                StatusCode::NOT_FOUND
            } else {
                status
            };
            let mut response = error_page::html(status, html);
            if let Some(push) = push_url {
                let headers = response.headers_mut();
                headers.insert(header::VARY, HeaderValue::from_static("HX-Request"));
                let encoded = utf8_percent_encode(&push, LOCATION).to_string();
                if let (true, Ok(value)) = (fragment, HeaderValue::from_str(&encoded)) {
                    headers.insert("hx-push-url", value);
                }
            }
            response
        }
        // A theme without 404.html is not a site error: serve the built-in page.
        Ok((Err(_), _, _)) if status == StatusCode::NOT_FOUND => error_page::plain(status),
        Ok((Err(error), _, _)) => {
            tracing::error!(%error, path = %url, "template error");
            match state.mode() {
                Mode::Dev => error_page::dev_template_error(state.root(), &url, &error),
                Mode::Serve => error_page::plain(StatusCode::INTERNAL_SERVER_ERROR),
            }
        }
        Err(error) => {
            tracing::error!(%error, path = %url, "page render failure");
            error_page::plain(StatusCode::INTERNAL_SERVER_ERROR)
        }
    }
}

/// The site's 404 page instead of an already rendered one (a detail page's `SHOW_404="Y"`).
async fn not_found_page(site: Arc<Site>, template: String, request: &RequestInfo) -> Response {
    let view = view::not_found(&site, request);
    let rendered = tokio::task::spawn_blocking(move || {
        let env = site.env_of(&template);
        let dir = layout::template_dir(&template);
        render_page_with_effects(env, &site.project, &dir, &view.body, &view.ctx)
    })
    .await;
    match rendered {
        Ok(Ok((html, _))) => error_page::html(StatusCode::NOT_FOUND, html),
        _ => error_page::plain(StatusCode::NOT_FOUND),
    }
}
