//! Login through external services: `/bitrix/tools/oauth/<name>.php`.
//!
//! Without `code` it is the start of login: the return address and a random `state` (with a PKCE key)
//! go into a short-lived cookie, the browser goes to the service. With `code` it is the callback: `state`
//! is matched against the cookie, the code is exchanged for a profile, then `AuthorizeUser`. An error
//! returns to the page with `auth_service_id` and `auth_service_error` (1 or 2).
//! The callback address is the same as in the previous system: service applications
//! need no reconfiguration after the migration.

mod authorize;
pub(crate) mod exchange;

use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bystrex_core::config::Config;
use bystrex_core::socserv::{self, Settings, AUTHORISATION_ERROR};
use bystrex_db::event_log::{self, Entry};
use bystrex_db::sessions;
use sha2::{Digest, Sha256};

use crate::auth;
use crate::error::AdminError;
use crate::params::Params;
use crate::urls::enc;
use crate::Admin;
use authorize::Outcome;

/// Cookie of a started login.
const COOKIE: &str = "BX_SOCSERV";
/// Handler path.
pub(crate) const PATH: &str = "/bitrix/tools/oauth/";
/// How many seconds to wait for the return from the service.
const STATE_TTL: u32 = 600;
/// How many minutes after login a new external service can be linked.
const LINK_FRESH_MIN: u32 = 15;

/// Callback address of service `tool` for the site the request came to.
/// `Host` is used only if it is the site address or a site domain from the settings: otherwise
/// a forged header would send the authorization code to a foreign domain.
pub(crate) fn redirect_uri(headers: &HeaderMap, config: &Config, tool: &str) -> String {
    let base_url = config.site().base_url.as_str();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| !h.is_empty() && !h.contains(['/', '\\', '@']))
        .filter(|h| known_host(config, h));
    let origin = match host {
        Some(host) => {
            let https = auth::is_https(headers) || base_url.starts_with("https://");
            format!("{}://{host}", if https { "https" } else { "http" })
        }
        None => base_url.trim_end_matches('/').to_owned(),
    };
    format!("{origin}{PATH}{tool}.php")
}

/// `host[:port]` matches the site address, or the name matches one of its domains.
fn known_host(config: &Config, host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.split(':').next().unwrap_or(host),
    };
    config.sites.iter().any(|s| {
        let authority = s
            .base_url
            .split_once("://")
            .map(|(_, rest)| rest.split('/').next().unwrap_or(rest));
        authority.is_some_and(|a| a.eq_ignore_ascii_case(host))
            || s.domains.iter().any(|d| d.eq_ignore_ascii_case(name))
    })
}

/// Return address: only a path on this site, without previous error parameters.
fn local_back(back: Option<&str>) -> String {
    let back = back.unwrap_or("/");
    let safe = back.starts_with('/')
        && !back.starts_with("//")
        && !back.contains(['\\', '\r', '\n'])
        && !back.chars().any(char::is_control);
    if !safe {
        return "/".into();
    }
    let (path, query) = back.split_once('?').unwrap_or((back, ""));
    let rest: Vec<&str> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .filter(|p| {
            let key = p.split('=').next().unwrap_or_default();
            !matches!(key, "auth_service_id" | "auth_service_error" | "logout")
        })
        .collect();
    if rest.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", rest.join("&"))
    }
}

/// `code_challenge` for PKCE: base64url without `=` of the key's SHA-256.
fn challenge(verifier: &str) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let hash = Sha256::digest(verifier.as_bytes());
    let mut out = String::new();
    for chunk in hash.chunks(3) {
        let n =
            chunk.iter().fold(0u32, |acc, b| (acc << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..=chunk.len() {
            out.push(char::from(ABC[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

fn redirect(to: &str, cookies: &[String]) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    let headers = response.headers_mut();
    if let Ok(v) = HeaderValue::from_str(to) {
        headers.insert(header::LOCATION, v);
    }
    for c in cookies {
        if let Ok(v) = HeaderValue::from_str(c) {
            headers.append(header::SET_COOKIE, v);
        }
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn with_error(back: &str, service: &str, code: u8) -> String {
    let sep = if back.contains('?') { '&' } else { '?' };
    format!(
        "{back}{sep}auth_service_id={}&auth_service_error={code}",
        enc(service)
    )
}

fn clear_state() -> String {
    format!("{COOKIE}=; Path={PATH}; HttpOnly; SameSite=Lax; Max-Age=0")
}

pub(crate) async fn oauth(
    State(admin): State<Admin>,
    Path(file): Path<String>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    match handle(&admin, &file, &uri, &headers).await {
        Ok(response) => response,
        Err(error) => crate::error_page(&admin, admin.app.mode(), &error),
    }
}

async fn log(admin: &Admin, user: i64, action: &str, service: &str) -> Result<(), AdminError> {
    let entry = Entry {
        user_id: Some(user),
        module: socserv::MODULE,
        action,
        object_kind: "user",
        object_id: user.to_string(),
        description: service.to_owned(),
    };
    Ok(event_log::push(admin.app.db(), &entry).await?)
}

async fn handle(
    admin: &Admin,
    file: &str,
    uri: &Uri,
    headers: &HeaderMap,
) -> Result<Response, AdminError> {
    let tool = file.strip_suffix(".php").ok_or(AdminError::NotFound)?;
    let provider = socserv::provider_by_tool(tool).ok_or(AdminError::NotFound)?;
    let settings = Settings::load(admin.app.root());
    let client = settings.client(provider).ok_or(AdminError::NotFound)?;
    let redirect_uri = redirect_uri(headers, &admin.app.site().await.project.config, tool);
    let query = Params::parse(uri.query().unwrap_or_default());
    let secure = if auth::is_https(headers) {
        "; Secure"
    } else {
        ""
    };

    if !query.has("code") && !query.has("error") {
        let back = local_back(query.get("backurl"));
        let state = auth::random_hex(16)?;
        let verifier = auth::random_hex(32)?;
        let to = client.authorize(&redirect_uri, &state, Some(&challenge(&verifier)));
        let cookie = format!(
            "{COOKIE}={tool}.{state}.{verifier}.{}; Path={PATH}; HttpOnly; SameSite=Lax; Max-Age={STATE_TTL}{secure}",
            enc(&back)
        );
        return Ok(redirect(&to, &[cookie]));
    }

    let saved = auth::cookie(headers, COOKIE).unwrap_or_default();
    let parts: Vec<&str> = saved.splitn(4, '.').collect();
    let back = parts.get(3).map(|b| {
        percent_encoding::percent_decode_str(b)
            .decode_utf8_lossy()
            .into_owned()
    });
    let back = local_back(back.as_deref());
    let fail = |code: u8| {
        Ok(redirect(
            &with_error(&back, provider.id, code),
            &[clear_state()],
        ))
    };
    let state = query.text("state");
    let fresh = parts.len() == 4 && parts[0] == tool && auth::same_token(parts[1], &state);
    if !fresh || query.has("error") {
        return fail(AUTHORISATION_ERROR);
    }
    let code = query.text("code");
    let device = query.get("device_id");
    let callback = exchange::Callback {
        code: &code,
        redirect_uri: &redirect_uri,
        verifier: parts[2],
        device_id: device,
        state: &state,
    };
    let profile = match exchange::profile(&admin.http, &client, &callback).await {
        Ok(p) => p,
        Err(error) => {
            tracing::warn!(service = provider.id, %error, "sign-in via the service failed");
            return fail(AUTHORISATION_ERROR);
        }
    };
    let db = admin.app.db();
    let viewer = auth::viewer(db, headers).await?;
    let fresh = match &viewer {
        Some(v) => sessions::is_fresh(db, &auth::token_hash(&v.token), LINK_FRESH_MIN).await?,
        None => false,
    };
    let who = viewer
        .as_ref()
        .map(|v| (v.user.id, v.groups.as_slice(), fresh));
    match authorize::run(db, &settings, provider.id, &profile, who).await? {
        Outcome::Login(user, created) => {
            let session = auth::open_session(db, user, false, auth::is_https(headers)).await?;
            if created {
                log(admin, user, "socserv.register", provider.id).await?;
            }
            log(admin, user, "login", provider.id).await?;
            Ok(redirect(&back, &[session.set_cookie, clear_state()]))
        }
        Outcome::Linked => {
            if let Some(v) = &viewer {
                log(admin, v.user.id, "socserv.link", provider.id).await?;
            }
            Ok(redirect(&back, &[clear_state()]))
        }
        Outcome::Error(code) => fail(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Attack: a forged `Host` does not send the authorization code to a foreign domain.
    #[test]
    fn forged_host_does_not_change_callback() {
        let config = Config::parse(
            "[[site]]\nid = \"s1\"\nbase_url = \"https://shop.test\"\n\
             domains = [\"shop.test\", \"www.shop.test\"]\n",
        )
        .unwrap();
        let uri = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            redirect_uri(&headers, &config, "oauth2")
        };
        let own = "https://shop.test/bitrix/tools/oauth/oauth2.php";
        assert_eq!(uri("evil.test"), own);
        assert_eq!(uri("shop.test.evil.test"), own);
        assert_eq!(uri("shop.test"), own);
        assert_eq!(
            uri("www.shop.test"),
            "https://www.shop.test/bitrix/tools/oauth/oauth2.php"
        );
        assert_eq!(
            uri("WWW.shop.test:443"),
            "https://WWW.shop.test:443/bitrix/tools/oauth/oauth2.php"
        );
    }

    #[test]
    fn back_urls_stay_on_site() {
        assert_eq!(
            local_back(Some("/personal/?a=1&auth_service_error=1")),
            "/personal/?a=1"
        );
        assert_eq!(local_back(Some("//evil.example/")), "/");
        assert_eq!(local_back(Some("https://evil.example/")), "/");
        assert_eq!(local_back(Some("/\\evil")), "/");
        assert_eq!(local_back(None), "/");
    }

    #[test]
    fn pkce_challenge() {
        // The example from RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
