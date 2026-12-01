//! Proactive protection on every request: the client address, the stop list, the rate
//! of form submissions and login attempts, security headers (HSTS only over HTTPS
//! behind a trusted proxy), the proactive filter (`waf`). Hits are written
//! to the event log by the `security` module ("Intrusion log"), no more than once a
//! minute per address and reason.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use bystrex_core::security::{client_ip, IpNet};
use bystrex_db::event_log::{self, Entry};

use crate::state::AppState;

/// The permissions and log module.
pub const MODULE: &str = "security";
const WINDOW: Duration = Duration::from_secs(60);
/// How often to reread the stop list: rules with an expiry lapse on their own.
const RELOAD: Duration = Duration::from_secs(60);

/// The request client address (a request extension). `None` means the address is unknown
/// (a request without a connection, for example in tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub Option<IpAddr>);

/// A counter per reason and address: the window start and the number of hits in it.
type Hits = HashMap<(&'static str, IpAddr), (Instant, u32)>;

#[derive(Default)]
pub(crate) struct Guard {
    stop: Mutex<(Vec<IpNet>, Option<Instant>)>,
    hits: Mutex<Hits>,
    logged: Mutex<HashMap<(&'static str, IpAddr), Instant>>,
    pub(crate) waf: crate::waf::Cache,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Guard {
    fn stale(&self) -> bool {
        lock(&self.stop).1.is_none_or(|at| at.elapsed() > RELOAD)
    }

    fn blocked(&self, ip: IpAddr) -> bool {
        lock(&self.stop).0.iter().any(|n| n.contains(ip))
    }

    /// Counts a hit; `false` means the `limit` per minute is exceeded.
    fn hit(&self, bucket: &'static str, ip: IpAddr, limit: u32) -> bool {
        if limit == 0 {
            return true;
        }
        let mut hits = lock(&self.hits);
        if hits.len() > 100_000 {
            hits.retain(|_, (start, _)| start.elapsed() < WINDOW);
        }
        let entry = hits.entry((bucket, ip)).or_insert((Instant::now(), 0));
        if entry.0.elapsed() >= WINDOW {
            *entry = (Instant::now(), 0);
        }
        entry.1 += 1;
        entry.1 <= limit
    }

    /// The first `action` hit from an address within a minute.
    fn first_in_window(&self, action: &'static str, ip: IpAddr) -> bool {
        let mut logged = lock(&self.logged);
        if logged.len() > 10_000 {
            logged.retain(|_, at| at.elapsed() < WINDOW);
        }
        match logged.get(&(action, ip)) {
            Some(at) if at.elapsed() < WINDOW => false,
            _ => {
                logged.insert((action, ip), Instant::now());
                true
            }
        }
    }
}

impl AppState {
    /// Rereads the stop list from the database, after an edit in the admin.
    pub async fn reload_stop_list(&self) {
        match bystrex_db::stop_list::active(&self.0.db).await {
            Ok(nets) => *lock(&self.0.security.stop) = (nets, Some(Instant::now())),
            Err(error) => tracing::error!(%error, "stop list not read"),
        }
    }

    /// Counts action `bucket` from address `ip` and writes the hit to the log.
    /// `false` means the per-minute limit is exceeded and the action must be rejected.
    pub async fn allow(&self, bucket: &'static str, ip: Option<IpAddr>, limit: u32) -> bool {
        let Some(ip) = ip else {
            return true;
        };
        if self.0.security.hit(bucket, ip, limit) {
            return true;
        }
        self.intrusion(ip, bucket, "request rate exceeded").await;
        false
    }

    /// An entry in the "Intrusion log", once a minute per address and reason.
    pub async fn intrusion(&self, ip: IpAddr, action: &'static str, description: &str) {
        if !self.0.security.first_in_window(action, ip) {
            return;
        }
        let entry = Entry {
            module: MODULE,
            action,
            object_kind: "ip",
            object_id: ip.to_string(),
            description: description.to_owned(),
            ..Entry::default()
        };
        if let Err(error) = event_log::push(&self.0.db, &entry).await {
            tracing::error!(%error, "intrusion log: record not added");
        }
    }
}

/// The protection layer for the site and the admin.
pub async fn layer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let site = state.site().await;
    let config = &site.project.config.security;
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let forwarded = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok());
    let proxies = config.proxies();
    let ip = peer.map(|peer| client_ip(peer, forwarded, &proxies));
    // The scheme and host from the client are accepted only through a trusted proxy.
    if peer.is_some_and(|peer| !proxies.iter().any(|n| n.contains(peer))) {
        request.headers_mut().remove("x-forwarded-proto");
        request.headers_mut().remove("x-forwarded-host");
    }
    let https = request
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"));
    let headers = config.headers;
    drop(site);
    request.extensions_mut().insert(ClientIp(ip));
    if let Some(ip) = ip {
        if state.0.security.stale() {
            state.reload_stop_list().await;
        }
        if state.0.security.blocked(ip) {
            state
                .intrusion(ip, "stop_list", "address in the stop list")
                .await;
            return crate::error_page::message(
                StatusCode::FORBIDDEN,
                "Access from your address is blocked.",
            );
        }
    }
    let mut response = crate::waf::run(&state, request, next).await;
    if headers {
        let h = response.headers_mut();
        let mut set = |name: header::HeaderName, value: &'static str| {
            if !h.contains_key(&name) {
                h.insert(name, HeaderValue::from_static(value));
            }
        };
        set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        set(header::REFERRER_POLICY, "strict-origin-when-cross-origin");
        set(header::X_FRAME_OPTIONS, "SAMEORIGIN");
        if https {
            set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
        }
    }
    response
}
