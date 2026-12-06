//! Sending webhooks: a signed POST to the subscriber's `https://` address.
//!
//! The address is checked when a subscription is saved and again before every
//! connection, after the name is resolved: the internal network, loopback,
//! link-local (cloud metadata) and service addresses are refused unless listed
//! in `[webhooks] allow`. The connection goes to the checked address, so a DNS
//! answer cannot change between the check and the request. Redirects are not
//! followed.

use std::net::{IpAddr, SocketAddr};
use std::sync::Weak;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bystrex_db::webhooks::delivery::{self, Due};
use sha2::{Digest, Sha256};

use crate::state::Inner;

const TIMEOUT: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(5);
const BATCH: u32 = 20;

/// Why an address is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("only https:// addresses are allowed")]
    NotHttps,
    #[error("the address is not valid")]
    Invalid,
    #[error("the name does not resolve")]
    Unresolved,
    #[error("the address {0} is in the internal network")]
    Internal(IpAddr),
}

/// Loopback, private, link-local, shared (CGNAT), multicast, documentation and
/// other addresses that are not on the public internet.
pub fn is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0)
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_internal(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || first == 0x2001 && v6.segments()[1] == 0xdb8
                || first == 0x64 // 64:ff9b::/96 translates to IPv4
        }
    }
}

/// The host and port of an `https://` address, without user info.
fn host_port(raw: &str) -> Result<(String, u16), AddressError> {
    let url = reqwest::Url::parse(raw).map_err(|_| AddressError::Invalid)?;
    if url.scheme() != "https" {
        return Err(AddressError::NotHttps);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AddressError::Invalid);
    }
    let host = url.host_str().ok_or(AddressError::Invalid)?;
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    Ok((host, url.port_or_known_default().unwrap_or(443)))
}

/// Resolves the address and checks every answer; returns the one to connect to.
pub async fn check(raw: &str, allow: &[IpAddr]) -> Result<(String, SocketAddr), AddressError> {
    let (host, port) = host_port(raw)?;
    let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host.as_str(), port))
            .await
            .map_err(|_| AddressError::Unresolved)?
            .collect(),
    };
    if let Some(bad) = addrs
        .iter()
        .map(SocketAddr::ip)
        .find(|ip| is_internal(*ip) && !allow.contains(ip))
    {
        return Err(AddressError::Internal(bad));
    }
    let first = addrs.first().copied().ok_or(AddressError::Unresolved)?;
    Ok((host, first))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|k| k ^ byte);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

/// `X-Bystrex-Signature`: `t=<unix time>,v1=<HMAC of "t.body">`.
pub fn signature(secret: &str, at: u64, body: &str) -> String {
    let mac = hmac_sha256(secret.as_bytes(), format!("{at}.{body}").as_bytes());
    format!("t={at},v1={}", hex(&mac))
}

/// Sends one delivery; returns the response code (none without an answer),
/// the start of the response and whether it was a success.
async fn send(due: &Due, allow: &[IpAddr]) -> (Option<u16>, String, bool) {
    let (host, addr) = match check(&due.url, allow).await {
        Ok(found) => found,
        Err(error) => return (None, error.to_string(), false),
    };
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .resolve(&host, addr)
        .build();
    let Ok(client) = client else {
        return (None, "no HTTP client".to_owned(), false);
    };
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let sent = client
        .post(&due.url)
        .header("Content-Type", "application/json")
        .header("User-Agent", "Bystrex-Webhooks")
        .header("X-Bystrex-Event", &due.event)
        .header("X-Bystrex-Delivery", &due.delivery)
        .header("X-Bystrex-Signature", signature(&due.secret, at, &due.body))
        .body(due.body.clone())
        .send()
        .await;
    match sent {
        Ok(response) => {
            let code = response.status();
            let text = response.text().await.unwrap_or_default();
            let text: String = text.chars().take(delivery::MAX_RESPONSE).collect();
            (Some(code.as_u16()), text, code.is_success())
        }
        Err(error) => (None, error.without_url().to_string(), false),
    }
}

/// Sends what is due; returns how many deliveries were tried.
pub(crate) async fn run_due(inner: &Inner, allow: &[IpAddr]) -> usize {
    let due = match delivery::due(&inner.db, BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::error!(%error, "webhook queue unavailable");
            return 0;
        }
    };
    for item in &due {
        let (code, text, ok) = send(item, allow).await;
        match delivery::record(&inner.db, item.id, code, &text, ok).await {
            Ok(delivery::Outcome::GaveUp) => {
                tracing::warn!(
                    webhook = item.webhook_id,
                    "webhook turned off after a day of failures"
                );
            }
            Ok(_) => {}
            Err(error) => tracing::error!(%error, "webhook: could not save the attempt"),
        }
    }
    due.len()
}

pub(crate) fn spawn(state: Weak<Inner>) {
    tokio::spawn(async move {
        loop {
            let Some(inner) = state.upgrade() else { return };
            let state = crate::state::AppState(inner);
            let allow = state.site().await.project.config.webhooks.allow.clone();
            run_due(&state.0, &allow).await;
            drop(state);
            tokio::time::sleep(IDLE).await;
        }
    });
}
