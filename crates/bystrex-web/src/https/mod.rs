//! Built-in HTTPS (`[https]`): certificates from an ACME service, renewed in
//! the background and swapped without a restart. The HTTP listener answers
//! only ACME checks and redirects everything else to HTTPS on a configured
//! domain: the `Host` header never chooses where to redirect or what to issue.

mod acme;
mod store;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use bystrex_core::https::HttpsConfig;

pub use acme::{due, obtain, AcmeError, Challenges, RENEW_BEFORE};
pub use store::{dir, leaf_info, server_config, Resolver};

/// How often the renewal worker looks at the certificate.
const CHECK_EVERY: Duration = Duration::from_secs(12 * 3600);
/// After a failed attempt the next one waits this long.
const RETRY_AFTER: Duration = Duration::from_secs(3600);

/// Built-in HTTPS of a running site.
pub struct Https {
    pub config: HttpsConfig,
    pub dir: PathBuf,
    pub challenges: Arc<Challenges>,
    pub resolver: Arc<Resolver>,
}

impl Https {
    pub fn new(root: &Path, config: HttpsConfig) -> Self {
        let dir = dir(root);
        let resolver = Arc::new(Resolver::default());
        resolver.load(&dir);
        Self {
            config,
            dir,
            challenges: Arc::default(),
            resolver,
        }
    }

    /// Gets or renews the certificate when it is due; `true` if a new one was saved.
    pub async fn maintain(&self, now: SystemTime) -> Result<bool, AcmeError> {
        if !due(&self.config, &self.dir, now) {
            return Ok(false);
        }
        obtain(&self.config, &self.dir, &self.challenges).await?;
        if !self.resolver.load(&self.dir) {
            return Err(AcmeError::Other(
                "the saved certificate does not load".into(),
            ));
        }
        tracing::info!(domains = ?self.config.domains, "certificate issued");
        Ok(true)
    }

    /// Checks the certificate now and then; the first check is immediate.
    pub fn spawn_renewal(self: Arc<Self>) {
        tokio::spawn(async move {
            loop {
                let wait = match self.maintain(SystemTime::now()).await {
                    Ok(_) => CHECK_EVERY,
                    Err(error) => {
                        tracing::error!(%error, "certificate not renewed");
                        RETRY_AFTER
                    }
                };
                tokio::time::sleep(wait).await;
            }
        });
    }

    /// The HTTP listener: ACME answers and the redirect to HTTPS.
    pub fn http_router(self: &Arc<Self>) -> Router {
        Router::new()
            .route("/.well-known/acme-challenge/{token}", get(challenge))
            .fallback(to_https)
            .with_state(self.clone())
    }
}

/// An ACME token: base64url characters only.
fn valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 256
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn challenge(State(https): State<Arc<Https>>, UrlPath(token): UrlPath<String>) -> Response {
    match valid_token(&token)
        .then(|| https.challenges.get(&token))
        .flatten()
    {
        Some(answer) => (
            [(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"))],
            answer,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `https://<domain><path>`: the request's host only if it is one of the domains.
pub fn redirect_target(config: &HttpsConfig, host: Option<&str>, uri: &Uri) -> Option<String> {
    let host = host
        .map(|h| h.split(':').next().unwrap_or_default().to_ascii_lowercase())
        .filter(|h| config.domains.contains(h))
        .or_else(|| config.domains.first().cloned())?;
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    let path = if path.starts_with('/') && !path.starts_with("//") {
        path
    } else {
        "/"
    };
    Some(format!("https://{host}{path}"))
}

async fn to_https(State(https): State<Arc<Https>>, headers: HeaderMap, uri: Uri) -> Response {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    match redirect_target(&https.config, host, &uri).and_then(|t| HeaderValue::from_str(&t).ok()) {
        Some(location) => (
            StatusCode::MOVED_PERMANENTLY,
            [(header::LOCATION, location)],
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `Strict-Transport-Security` for HTTPS answers when `hsts = true`.
pub const HSTS: &str = "max-age=31536000";
