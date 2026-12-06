//! 1C exchange: `/bitrix/admin/1c_exchange.php?type=catalog&mode=…`.
//! The protocol is the standard CommerceML exchange; security measures:
//! `sessid` is always checked, the file name is allowlisted, the exchange folder
//! lies outside the site root and is size-limited, the archive is unpacked
//! with limits. The session cookie is not set in the browser: 1C takes it from the response body,
//! so a foreign page cannot act on behalf of 1C.

mod files;
mod job;
mod journal;
mod record;
mod sale;

use std::io::Write;
use std::path::{Path, PathBuf};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use bystrex_1c::exchange::{filename, text, Reply, CONTENT_TYPE};
use bystrex_core::exchange_1c::ExchangeConfig;
use bystrex_db::catalog::exchange as store;
use bystrex_db::event_log::{self, Entry};
use bystrex_db::{groups, users};

pub(crate) use job::Jobs;

use crate::auth;
use crate::error::AdminError;
use crate::params::Params;
use crate::Admin;

/// Session cookie name 1C receives in the `checkauth` response.
const COOKIE: &str = "BYSTREX_1C";
const SESSION_HOURS: u32 = 12;
/// Exchange folder limit: appending without a limit would fill the disk.
const MAX_DIR: u64 = 8 << 30;
const FAILED: &str = "login.failed";
const MAX_FAILURES: i64 = 10;
const FAILURE_WINDOW_MIN: u32 = 10;

/// Catalog exchange folder: outside `data/upload/`, the server does not serve it.
pub(crate) fn exchange_dir(root: &Path) -> PathBuf {
    root.join("data").join("1c_catalog")
}

fn reply(r: &Reply) -> Response {
    let mut response = (StatusCode::OK, r.body()).into_response();
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE));
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Login and password from `Authorization: Basic`. A `<host>\` prefix on the login
/// is dropped; non-UTF-8 is read as windows-1251.
fn basic(headers: &HeaderMap) -> Option<(String, String)> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, data) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()?;
    let text = match String::from_utf8(raw) {
        Ok(text) => text,
        Err(e) => encoding_rs::WINDOWS_1251
            .decode(e.as_bytes())
            .0
            .into_owned(),
    };
    let (login, password) = text.split_once(':')?;
    let login = login.rsplit_once('\\').map_or(login, |(_, l)| l);
    Some((login.trim().to_owned(), password.to_owned()))
}

pub(crate) async fn handle(
    State(admin): State<Admin>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    client: Option<axum::Extension<bystrex_web::security::ClientIp>>,
    body: Bytes,
) -> Response {
    let client = client.and_then(|c| c.0 .0);
    let answer = match run(&admin, &method, &uri, &headers, client, &body).await {
        Ok(answer) => answer,
        Err(e) => {
            tracing::error!(error = %e, "1C exchange");
            Some(Reply::failure(
                "Internal server error. Details are in the log.",
            ))
        }
    };
    if let Some(r) = &answer {
        journal::write(&admin, uri.query().unwrap_or_default(), &headers, COOKIE, r).await;
    }
    if admin.app.site().await.project.config.exchange_1c.record {
        let text = answer.as_ref().map(Reply::render).unwrap_or_default();
        let step = record::Step {
            method: &method,
            query: uri.query().unwrap_or_default(),
            headers: &headers,
            body: &body,
            status: if answer.is_some() { 200 } else { 404 },
            response: &text,
        };
        record::write(admin.app.root(), COOKIE, step).await;
    }
    match answer {
        Some(r) => reply(&r),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn run(
    admin: &Admin,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    client: Option<std::net::IpAddr>,
    body: &Bytes,
) -> Result<Option<Reply>, AdminError> {
    let site = admin.app.site().await;
    let modules = &site.project.config.modules;
    // A disabled exchange does not respond at all: the address does not reveal that the site runs Bystrex.
    if !(modules.exchange_1c && modules.catalog) {
        return Ok(None);
    }
    let query = Params::parse(uri.query().unwrap_or_default());
    let module = match query.get("type") {
        Some("catalog") => "catalog",
        Some("sale") if modules.shop => "sale",
        _ => return Ok(Some(Reply::failure(text::UNKNOWN_TYPE))),
    };
    let db = admin.app.db();
    bystrex_db::catalog::ensure(db).await?;
    let mode = query.get("mode").unwrap_or_default();
    if mode == "checkauth" {
        let limit = site.project.config.security.login_limit;
        return checkauth(admin, headers, client, limit).await.map(Some);
    }
    let Some(token) = auth::cookie(headers, COOKIE) else {
        return Ok(Some(Reply::failure(text::BAD_AUTH)));
    };
    let hash = auth::token_hash(&token);
    let Some(session) = store::session(db, &hash).await? else {
        return Ok(Some(Reply::failure(text::BAD_AUTH)));
    };
    let sent = query
        .get("sessid")
        .or_else(|| {
            headers
                .get("x-bitrix-csrf-token")
                .and_then(|v| v.to_str().ok())
        })
        .unwrap_or_default();
    if !auth::same_token(sent, &session.sessid) {
        return Ok(Some(Reply::failure(text::BAD_SOURCE)));
    }
    let user_groups = users::active_groups(db, session.user_id).await?;
    if groups::module_letter(db, &user_groups, module).await? != groups::FULL_MODULE {
        return Ok(Some(Reply::failure(text::NO_RIGHTS)));
    }
    if module == "sale" {
        return sale::run(admin, mode).await.map(Some);
    }
    let dir = exchange_dir(admin.app.root());
    let settings = &site.project.config.exchange_1c;
    Ok(Some(match mode {
        "init" => init(&dir, settings),
        "file" if method == Method::POST => match query.get("filename").and_then(filename) {
            Some(name) => file(db, &hash, &dir, &name, body, settings).await?,
            None => Reply::failure(text::UNKNOWN_COMMAND),
        },
        "import" => match query.get("filename").and_then(filename) {
            Some(name) => {
                job::import(admin, &hash, session.archive.as_deref(), &dir, &name).await?
            }
            None => Reply::failure(text::UNKNOWN_COMMAND),
        },
        "deactivate" => match query
            .get("timestamp")
            .and_then(|t| t.parse::<i64>().ok())
            .filter(|t| *t > 0)
        {
            Some(ts) => job::deactivate(admin, ts).await?,
            None => Reply::failure(text::DEACTIVATE_FAILED),
        },
        "complete" => {
            let data = serde_json::json!({ "type": "catalog" });
            if let Err(e) = admin.app.emit_after("after:1c.complete", &data).await {
                tracing::warn!(error = %e, "1C exchange: after:1c.complete event");
            }
            Reply::success(text::COMPLETE)
        }
        _ => Reply::failure(text::UNKNOWN_COMMAND),
    }))
}

async fn checkauth(
    admin: &Admin,
    headers: &HeaderMap,
    client: Option<std::net::IpAddr>,
    limit: u32,
) -> Result<Reply, AdminError> {
    let db = admin.app.db();
    if !admin.app.allow("login", client, limit).await {
        return Ok(Reply::failure(text::BAD_AUTH));
    }
    let Some((login, password)) = basic(headers) else {
        return Ok(Reply::failure(text::BAD_AUTH));
    };
    let key = login.to_lowercase();
    // Password guessing through the exchange is blocked by the same counter as the login form.
    if event_log::count_recent(db, FAILED, &key, FAILURE_WINDOW_MIN).await? >= MAX_FAILURES {
        return Ok(Reply::failure(text::BAD_AUTH));
    }
    let Some(user) = auth::check_credentials(db, &login, &password).await? else {
        let entry = Entry {
            module: "main",
            action: FAILED,
            object_kind: "user",
            object_id: key,
            ..Entry::default()
        };
        event_log::push(db, &entry).await?;
        return Ok(Reply::failure(text::BAD_AUTH));
    };
    let token = auth::random_hex(32)?;
    let sessid = auth::random_hex(16)?;
    store::open(db, &auth::token_hash(&token), user, &sessid, SESSION_HOURS).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(Reply::success(format!(
        "{COOKIE}\n{token}\nsessid={sessid}\ntimestamp={now}\n"
    )))
}

fn init(dir: &Path, settings: &ExchangeConfig) -> Reply {
    let fresh = match std::fs::remove_dir_all(dir) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !fresh || std::fs::create_dir_all(dir).is_err() {
        return Reply::failure(text::INIT_FAILED);
    }
    let zip = if settings.zip { "yes" } else { "no" };
    Reply::raw(format!("zip={zip}\nfile_limit={}", settings.file_limit))
}

/// Exchange folder size in bytes.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

async fn file(
    db: &bystrex_db::Db,
    session: &str,
    dir: &Path,
    name: &str,
    body: &Bytes,
    settings: &ExchangeConfig,
) -> Result<Reply, AdminError> {
    let archive = name.to_ascii_lowercase().ends_with(".zip");
    // Archives are disabled: the unpacker is not reachable from outside at all.
    if archive && !settings.zip {
        return Ok(Reply::failure(text::UNKNOWN_COMMAND));
    }
    let size = body.len() as u64;
    if size > settings.file_limit || dir_size(dir) + size > MAX_DIR {
        return Ok(Reply::failure(text::TOO_BIG));
    }
    let path = dir.join(name);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
        })
        .and_then(|mut f| f.write_all(body));
    if written.is_err() {
        return Ok(Reply::failure(text::write_failed(name)));
    }
    if archive {
        store::set_archive(db, session, Some(name)).await?;
    }
    Ok(Reply::success(""))
}
