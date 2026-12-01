//! The administrator panel on site pages and edit mode.
//! For a user with admin access the bar is inserted right after `<body>`;
//! `?bitrix_include_areas=Y|N` turns edit mode on and off, the choice is remembered in a cookie.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use bystrex_web::edit_area::EditMode;

use crate::auth::{self, Viewer};
use crate::{can_enter, urls, Admin};

/// Address parameter that toggles edit mode.
pub const TOGGLE: &str = "bitrix_include_areas";
/// Edit mode cookie.
pub const COOKIE: &str = "BYSTREX_EDIT";
/// A page larger than this gets no panel (and is served as is).
const MAX_PAGE: usize = 16 * 1024 * 1024;

const STYLE: &str = "<style>\
.bx-panel{position:sticky;top:0;z-index:10000;display:flex;flex-wrap:wrap;gap:4px 16px;\
align-items:center;padding:6px 16px;background:#1f2933;color:#e4e7eb;\
font:13px/1.4 system-ui,sans-serif}\
.bx-panel a{color:#9fd3ff;text-decoration:none}.bx-panel a:hover{text-decoration:underline}\
.bx-panel .bx-panel-on{color:#b5f0a3;font-weight:600}.bx-panel .bx-panel-user{margin-left:auto}\
.bx-edit-area{position:relative;outline:1px dashed #d64545;outline-offset:2px;min-height:24px}\
.bx-edit-area-button{position:absolute;top:-12px;right:0;z-index:9999;padding:1px 8px;\
background:#d64545;color:#fff!important;font:12px/1.6 system-ui,sans-serif;border-radius:3px;\
text-decoration:none;opacity:.85}.bx-edit-area-button:hover{opacity:1}\
.bx-edit-item{display:inline-flex;gap:6px;margin:0 6px;font:12px/1.6 system-ui,sans-serif}\
.bx-edit-item a,.bx-edit-item button{padding:0 6px;border:0;border-radius:3px;background:#d64545;\
color:#fff!important;font:inherit;text-decoration:none;cursor:pointer}\
.bx-edit-item form{display:inline;margin:0}\
</style>";

/// Deletion from edit mode: confirmation and the session form key.
const SCRIPT: &str = "<script>document.addEventListener('submit',function(e){\
var f=e.target;if(!f.classList||!f.classList.contains('bx-edit-delete'))return;\
if(!window.confirm(f.getAttribute('data-bx-confirm'))){e.preventDefault();return}\
var i=document.createElement('input');i.type='hidden';i.name='sessid';\
i.value=document.getElementById('bx-panel').getAttribute('data-sessid');f.appendChild(i)},true)</script>";

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The `bitrix_include_areas` value from the address, if present.
fn toggle(query: Option<&str>) -> Option<bool> {
    query?
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == TOGGLE)
        .map(|(_, v)| v.eq_ignore_ascii_case("Y"))
}

fn panel_html(viewer: &Viewer, path: &str, edit: bool) -> String {
    let (state, class, switch) = if edit {
        ("on", "bx-panel-on", "N")
    } else {
        ("off", "", "Y")
    };
    let script = if edit { SCRIPT } else { "" };
    format!(
        "{STYLE}<div class=\"bx-panel\" id=\"bx-panel\" data-sessid=\"{sessid}\">\
         <a href=\"{base}\">Administration</a>\
         <a class=\"{class}\" href=\"{path}?{TOGGLE}={switch}\">Edit mode: {state}</a>\
         <span class=\"bx-panel-user\">{user}</span>\
         <a href=\"{base}?logout=yes&amp;sessid={sessid}\">Sign out</a></div>{script}",
        base = urls::BASE,
        sessid = escape(&viewer.csrf),
        path = escape(path),
        user = escape(&viewer.user.login),
    )
}

/// Inserts the panel after the opening `<body ...>` tag.
fn inject(html: &str, panel: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let at = lower.find("<body")?;
    let end = at + lower[at..].find('>')? + 1;
    Some(format!("{}{panel}{}", &html[..end], &html[end..]))
}

/// Only site pages: static files and service addresses pass by.
fn is_page(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or_default();
    let static_ext = file
        .rsplit_once('.')
        .is_some_and(|(_, ext)| !matches!(ext, "html" | "htm" | "php"));
    !static_ext && path != "/healthz" && !path.starts_with("/upload/")
}

async fn viewer_with_access(admin: &Admin, headers: &HeaderMap) -> Option<Viewer> {
    auth::session_token(headers)?;
    let db = admin.app.db();
    let viewer = auth::viewer(db, headers).await.ok()??;
    let site = admin.app.site().await;
    can_enter(db, &site, &viewer).await.ok()?.then_some(viewer)
}

pub(crate) async fn layer(
    State(admin): State<Admin>,
    mut request: Request,
    next: Next,
) -> Response {
    if !is_page(request.uri().path()) {
        return next.run(request).await;
    }
    let headers = request.headers().clone();
    let Some(viewer) = viewer_with_access(&admin, &headers).await else {
        return next.run(request).await;
    };
    let switched = toggle(request.uri().query());
    let edit =
        switched.unwrap_or_else(|| auth::cookie(request.headers(), COOKIE).as_deref() == Some("Y"));
    if edit {
        request.extensions_mut().insert(EditMode);
    }
    // The panel is inserted into uncompressed HTML.
    request.headers_mut().remove(header::ACCEPT_ENCODING);
    let path = request.uri().path().to_owned();
    let response = next.run(request).await;
    let html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    let (mut parts, body) = response.into_parts();
    let body = if html {
        match axum::body::to_bytes(body, MAX_PAGE).await {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let panel = panel_html(&viewer, &path, edit);
                parts.headers.remove(header::CONTENT_LENGTH);
                parts
                    .headers
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                Body::from(inject(&text, &panel).unwrap_or_else(|| text.into_owned()))
            }
            Err(error) => {
                tracing::error!(%error, "page not read for the admin panel");
                Body::empty()
            }
        }
    } else {
        body
    };
    let mut response = Response::from_parts(parts, body);
    if let Some(on) = switched {
        let value = format!(
            "{COOKIE}={}; Path=/; HttpOnly; SameSite=Lax",
            if on { "Y" } else { "N" }
        );
        if let Ok(value) = HeaderValue::from_str(&value) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injects_after_body_and_detects_pages() {
        let out = inject("<html><BODY class=\"x\"><p>", "[P]");
        assert_eq!(out.as_deref(), Some("<html><BODY class=\"x\">[P]<p>"));
        assert!(inject("<p>fragment</p>", "[P]").is_none());
        assert!(is_page("/news/") && is_page("/about.html") && is_page("/"));
        assert!(!is_page("/local/templates/main/template_styles.css"));
        assert_eq!(toggle(Some("a=1&bitrix_include_areas=Y")), Some(true));
    }
}
