//! Recording exchange sessions for protocol tests (`fixtures/1c/sessions/`).
//! Enabled with `[exchange_1c] record = true`.
//!
//! A session is a `data/1c_sessions/<start seconds>/` directory: `exchange.ndjson`
//! with a line per request and request bodies `0001.body`, `0002.body`… Each
//! `checkauth` starts a new session. The password, login and cookie are not
//! recorded; `sessid`, the cookie value and the timestamp from the `checkauth` response
//! are replaced with the `{sessid}`, `{cookie}`, `{timestamp}` markers.

use std::io::Write;
use std::path::{Path, PathBuf};

use axum::http::{header, HeaderMap, Method};
use serde::Serialize;
use tokio::sync::Mutex;

/// 1C sends requests one at a time, but two simultaneous sessions must not mix lines.
static LOCK: Mutex<()> = Mutex::const_new(());

pub(crate) fn sessions_dir(root: &Path) -> PathBuf {
    root.join("data").join("1c_sessions")
}

pub(crate) struct Step<'a> {
    pub method: &'a Method,
    pub query: &'a str,
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
    pub status: u16,
    pub response: &'a str,
}

#[derive(Serialize)]
struct Line<'a> {
    n: usize,
    method: &'a str,
    query: String,
    /// Whether there was an `Authorization: Basic` header (the header itself is not written).
    auth: bool,
    /// Whether there was an exchange session cookie.
    cookie: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_type: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    status: u16,
    response: String,
}

/// Writes a session step. A write error does not disturb the exchange: it only shows in the log.
pub(crate) async fn write(root: &Path, cookie_name: &str, step: Step<'_>) {
    let _guard = LOCK.lock().await;
    if let Err(e) = append(&sessions_dir(root), cookie_name, &step) {
        tracing::warn!(error = %e, "1C exchange: session record");
    }
}

fn append(base: &Path, cookie_name: &str, step: &Step<'_>) -> std::io::Result<()> {
    let checkauth = mode(step.query) == Some("checkauth");
    let dir = match latest(base)? {
        Some(dir) if !checkauth => dir,
        _ => fresh(base)?,
    };
    let log = dir.join("exchange.ndjson");
    let n = match std::fs::read(&log) {
        Ok(bytes) => bytes.iter().filter(|b| **b == b'\n').count() + 1,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 1,
        Err(e) => return Err(e),
    };
    let body = if step.body.is_empty() {
        None
    } else {
        let name = format!("{n:04}.body");
        std::fs::write(dir.join(&name), step.body)?;
        Some(name)
    };
    let text = |name| step.headers.get(name).and_then(|v| v.to_str().ok());
    let line = Line {
        n,
        method: step.method.as_str(),
        query: mask_query(step.query),
        auth: step.headers.contains_key(header::AUTHORIZATION),
        cookie: crate::auth::cookie(step.headers, cookie_name).is_some(),
        content_type: text(header::CONTENT_TYPE),
        user_agent: text(header::USER_AGENT),
        body,
        status: step.status,
        response: if checkauth {
            mask_checkauth(step.response)
        } else {
            step.response.to_owned()
        },
    };
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log)?;
    let mut text = serde_json::to_string(&line)?;
    text.push('\n');
    file.write_all(text.as_bytes())
}

fn mode(query: &str) -> Option<&str> {
    query.split('&').find_map(|p| p.strip_prefix("mode="))
}

/// `sessid` and the timestamp from `checkauth` (1C returns it in `deactivate`)
/// are replaced with markers; the rest is as 1C sent it.
fn mask_query(query: &str) -> String {
    query
        .split('&')
        .map(|p| {
            if p.starts_with("sessid=") {
                "sessid={sessid}"
            } else if p.starts_with("timestamp=") {
                "timestamp={timestamp}"
            } else {
                p
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The `checkauth` response: session keys as markers, the rest as is.
fn mask_checkauth(response: &str) -> String {
    let lines: Vec<&str> = response.split('\n').collect();
    if lines.first() != Some(&"success") {
        return response.to_owned();
    }
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| match i {
            2 => "{cookie}",
            _ if l.starts_with("sessid=") => "sessid={sessid}",
            _ if l.starts_with("timestamp=") => "timestamp={timestamp}",
            _ => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The last started session.
fn latest(base: &Path) -> std::io::Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(base) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut best: Option<String> = None;
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            && best.as_ref().is_none_or(|b| name > *b)
        {
            best = Some(name);
        }
    }
    Ok(best.map(|name| base.join(name)))
}

/// Directory of a new session: start seconds, with a number on collision.
fn fresh(base: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(base)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for i in 0..1000u32 {
        let name = if i == 0 {
            format!("{secs:012}")
        } else {
            format!("{secs:012}-{i:03}")
        };
        let dir = base.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many sessions per second"))
}
