//! The proactive filter (WAF): every request to the site and the admin is checked for
//! SQL injection, XSS and path or PHP injection, in address parameters, cookies,
//! form fields and JSON. The reaction is configured in the admin: neutralize the data,
//! clear it or leave it; the attempt is written to the intrusion log, and the attacker's
//! address can be blocked with the stop list. Not checked: pages matching exclusion
//! masks and requests from users with the filter bypass right and a valid `sessid`.

pub mod detect;
mod entities;
mod request;

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::Response;
use bystrex_db::security_filter::FilterSettings;

pub use request::Action;
use request::{boundary, Hit, Scan};

use crate::security::ClientIp;
use crate::state::AppState;

/// How often to reread the settings if they were not saved through the admin.
const RELOAD: Duration = Duration::from_secs(60);
/// The site request body is read up to this size, as by the handlers.
const SITE_BODY: usize = 2 * 1024 * 1024;
/// In the admin, with headroom for a file upload to the media library.
const ADMIN_BODY: usize = bystrex_core::media::MAX_SIZE + 1024 * 1024;
/// How many value characters go into the log.
const LOG_VALUE: usize = 300;

/// The current settings.
#[derive(Debug, Clone)]
pub struct Settings {
    pub active: bool,
    pub action: Action,
    pub stop: bool,
    pub duration: u32,
    pub log: bool,
    pub masks: Vec<String>,
}

impl From<FilterSettings> for Settings {
    fn from(s: FilterSettings) -> Self {
        Self {
            active: s.active,
            action: Action::parse(&s.action),
            stop: s.stop,
            duration: s.duration,
            log: s.log,
            masks: s.masks,
        }
    }
}

impl Settings {
    fn excluded(&self, path: &str) -> bool {
        self.masks.iter().any(|m| glob(m, path))
    }
}

/// A mask with `*`: any sequence of characters.
pub fn glob(mask: &str, text: &str) -> bool {
    let (m, t) = (mask.as_bytes(), text.as_bytes());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < m.len() && m[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if i < m.len() && m[i] == t[j] {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    m[i..].iter().all(|b| *b == b'*')
}

/// The right to pass a request without the filter. The admin grants it: a user with the
/// bypass right on the `security` module and their session's `sessid` in the request.
pub trait Bypass: Send + Sync {
    fn allows<'a>(
        &'a self,
        state: &'a AppState,
        headers: &'a HeaderMap,
        sessid: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
}

#[derive(Default)]
pub(crate) struct Cache {
    settings: Mutex<Option<(Arc<Settings>, Instant)>>,
    bypass: OnceLock<Arc<dyn Bypass>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    /// Plugs in the filter bypass right check (once, at startup).
    pub fn set_filter_bypass(&self, bypass: Arc<dyn Bypass>) {
        let _ = self.0.security.waf.bypass.set(bypass);
    }

    /// Rereads the filter settings, after an edit in the admin.
    pub async fn reload_filter(&self) -> Arc<Settings> {
        let settings = match bystrex_db::security_filter::get(&self.0.db).await {
            Ok(s) => Arc::new(Settings::from(s)),
            Err(error) => {
                tracing::error!(%error, "proactive filter settings not read");
                // Without settings the filter works with safe defaults.
                Arc::new(Settings {
                    active: true,
                    action: Action::Filter,
                    stop: false,
                    duration: 30,
                    log: true,
                    masks: Vec::new(),
                })
            }
        };
        *lock(&self.0.security.waf.settings) = Some((settings.clone(), Instant::now()));
        settings
    }

    async fn filter_settings(&self) -> Arc<Settings> {
        let cached = lock(&self.0.security.waf.settings).clone();
        match cached {
            Some((settings, at)) if at.elapsed() < RELOAD => settings,
            _ => self.reload_filter().await,
        }
    }
}

enum BodyKind {
    Form,
    Json,
    Multipart(String),
}

fn body_kind(headers: &HeaderMap) -> Option<BodyKind> {
    let ct = headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
    let main = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match main.as_str() {
        "application/x-www-form-urlencoded" => Some(BodyKind::Form),
        "multipart/form-data" => boundary(ct).map(BodyKind::Multipart),
        m if m == "application/json" || m.ends_with("+json") => Some(BodyKind::Json),
        _ => None,
    }
}

fn with_query(uri: &Uri, query: &str) -> Uri {
    let mut parts = uri.clone().into_parts();
    let pq = format!("{}?{query}", uri.path());
    parts.path_and_query = pq.parse().ok().or_else(|| uri.path().parse().ok());
    Uri::from_parts(parts).unwrap_or_else(|_| uri.clone())
}

fn short(value: &str) -> String {
    let mut out: String = value.chars().take(LOG_VALUE).collect();
    if out.len() < value.len() {
        out.push('…');
    }
    out
}

async fn report(state: &AppState, ip: Option<IpAddr>, hits: &[Hit]) {
    let Some(ip) = ip else {
        return;
    };
    let mut seen = Vec::new();
    for hit in hits {
        if seen.contains(&hit.kind) {
            continue;
        }
        seen.push(hit.kind);
        let text = format!(
            "Proactive filter, {}: {} = {}",
            hit.kind.title(),
            hit.name,
            short(&hit.value)
        );
        state.intrusion(ip, hit.kind.action(), &text).await;
    }
}

/// Checks the request and passes it on: original, neutralized or not at all
/// (403 if the attacker's address is blocked by the stop list).
pub(crate) async fn run(state: &AppState, request: Request, next: Next) -> Response {
    let settings = state.filter_settings().await;
    if !settings.active || settings.excluded(request.uri().path()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let mut scan = Scan::new(settings.action);
    let query = parts.uri.query().and_then(|q| scan.urlencoded("GET", q));
    let cookies: Vec<&str> = parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    let cookie = (!cookies.is_empty())
        .then(|| cookies.join("; "))
        .and_then(|c| scan.cookies(&c));
    let (original, new_body): (Option<Bytes>, Option<Vec<u8>>) = match body_kind(&parts.headers) {
        Some(kind) => {
            let limit = if parts.uri.path().starts_with("/bitrix/admin/") {
                ADMIN_BODY
            } else {
                SITE_BODY
            };
            let Ok(bytes) = to_bytes(body, limit).await else {
                return crate::error_page::message(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "The request is too large or was not sent in full.",
                );
            };
            let new = match kind {
                BodyKind::Form => std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|t| scan.urlencoded("POST", t))
                    .map(String::into_bytes),
                BodyKind::Json => scan.json(&bytes),
                BodyKind::Multipart(b) => scan.multipart(&bytes, &b),
            };
            (Some(bytes), new)
        }
        None => {
            if scan.hits.is_empty() {
                return next.run(Request::from_parts(parts, body)).await;
            }
            (None, None)
        }
    };
    let body = || original.clone().map_or_else(Body::empty, Body::from);
    if scan.hits.is_empty() {
        return next.run(Request::from_parts(parts, body())).await;
    }
    if let Some(bypass) = state.0.security.waf.bypass.get() {
        if bypass
            .allows(state, &parts.headers, scan.sessid.as_deref())
            .await
        {
            return next.run(Request::from_parts(parts, body())).await;
        }
    }
    let ip = parts.extensions.get::<ClientIp>().and_then(|c| c.0);
    if settings.log {
        report(state, ip, &scan.hits).await;
    }
    if let (true, Some(ip)) = (settings.stop, ip) {
        let note = format!("Proactive filter: {}", scan.hits[0].kind.title());
        match bystrex_db::stop_list::block(&state.0.db, &ip.to_string(), settings.duration, &note)
            .await
        {
            Ok(_) => state.reload_stop_list().await,
            Err(error) => {
                tracing::error!(%error, "stop list: the attacker's address was not added")
            }
        }
        return crate::error_page::message(
            StatusCode::FORBIDDEN,
            "Access from your address is blocked.",
        );
    }
    if let Some(query) = query {
        parts.uri = with_query(&parts.uri, &query);
    }
    if let Some(cookie) = cookie.and_then(|c| HeaderValue::from_str(&c).ok()) {
        parts.headers.remove(header::COOKIE);
        parts.headers.insert(header::COOKIE, cookie);
    }
    let body = match new_body {
        Some(new) => {
            parts
                .headers
                .insert(header::CONTENT_LENGTH, HeaderValue::from(new.len()));
            Body::from(new)
        }
        None => body(),
    };
    next.run(Request::from_parts(parts, body)).await
}

#[cfg(test)]
mod tests {
    use super::glob;

    #[test]
    fn masks() {
        assert!(glob("/bitrix/*", "/bitrix/admin/index.php"));
        assert!(glob("*/news/*", "/ru/news/2024/"));
        assert!(glob("/api/lead/", "/api/lead/"));
        assert!(!glob("/bitrix/*", "/catalog/"));
        assert!(!glob("*/news/*", "/news"));
        assert!(glob("*", ""));
    }
}
