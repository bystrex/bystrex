//! Safe file serving and admin headers.
//!
//! - `/upload`: the browser itself shows only images (except SVG), video, audio
//!   and PDF; everything else is downloaded as `application/octet-stream`. Every
//!   response is in a CSP sandbox: even HTML that got into uploads during migration
//!   will not run a script at the site's address. Hidden files (`.htaccess`) are not served.
//! - `/local/templates`: only static files from an extension allowlist are
//!   served; template sources and settings are not. The path is checked after
//!   decoding, the same one the file server would open.
//! - Admin: strict CSP (only our own scripts and styles), responses are not cached.

use axum::extract::Request;
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;

/// Uploads CSP: a document without scripts, forms and subresources.
pub const UPLOAD_CSP: &str = "sandbox; default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'";
/// Admin CSP: only our own scripts and styles, nothing inline; images also from
/// external HTTPS sources (previews of file properties linking to another site).
pub const ADMIN_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; \
img-src 'self' data: blob: https:; font-src 'self'; connect-src 'self'; frame-ancestors 'self'; \
base-uri 'none'; object-src 'none'";

/// Site template static file extensions.
pub const TEMPLATE_STATIC: &[&str] = &[
    "css", "js", "mjs", "map", "png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico", "bmp",
    "woff", "woff2", "ttf", "otf", "eot", "mp4", "webm", "mp3", "ogg", "txt", "pdf",
];

/// The request path after decoding; `None` means not UTF-8 or a hidden file.
fn visible_path(request: &Request) -> Option<String> {
    let path = percent_decode_str(request.uri().path())
        .decode_utf8()
        .ok()?
        .into_owned();
    let hidden = path
        .split(['/', '\\'])
        .any(|segment| segment.starts_with('.'));
    (!hidden && !path.contains('\0')).then_some(path)
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

/// A type that is safe to show in the browser.
fn shows_inline(content_type: &str) -> bool {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    (mime.starts_with("image/") && !mime.contains("svg"))
        || mime.starts_with("video/")
        || mime.starts_with("audio/")
        || mime == "application/pdf"
}

/// The layer for `/upload`.
pub async fn upload(request: Request, next: Next) -> Response {
    if visible_path(&request).is_none() {
        return not_found();
    }
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    let content_type = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let pdf = content_type.starts_with("application/pdf");
    if !shows_inline(content_type) {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        h.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
    // The built-in PDF viewer does not work in a sandbox and lives in its own origin.
    if !pdf {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(UPLOAD_CSP),
        );
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// The layer for `/local/templates`: only allowlisted static files.
pub async fn template_static(request: Request, next: Next) -> Response {
    let Some(path) = visible_path(&request) else {
        return not_found();
    };
    let allowed = path.rsplit_once('.').is_some_and(|(_, ext)| {
        !ext.contains('/') && TEMPLATE_STATIC.contains(&ext.to_ascii_lowercase().as_str())
    });
    if !allowed {
        return not_found();
    }
    next.run(request).await
}

/// The admin layer: CSP and no page caching.
pub async fn admin(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(ADMIN_CSP),
        );
    }
    let html = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    if html && !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}
