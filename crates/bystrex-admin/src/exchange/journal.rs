//! Exchange session log: what 1C sent and what the site answered.
//! The `checkauth` response with session keys is not logged, only the fact of the login.

use axum::http::HeaderMap;
use bystrex_1c::exchange::{Reply, Status};
use bystrex_db::catalog::exchange as store;
use bystrex_db::catalog::exchange_log::{self, Step};

use crate::auth;
use crate::params::Params;
use crate::Admin;

/// The session in the log is the start of the token hash: it cannot be used to log in, but the steps
/// of one session are seen together.
fn session_id(token: &str) -> (String, String) {
    let hash = auth::token_hash(token);
    (hash.chars().take(16).collect(), hash)
}

pub(super) async fn write(
    admin: &Admin,
    query: &str,
    headers: &HeaderMap,
    cookie: &str,
    reply: &Reply,
) {
    if let Err(e) = push(admin, query, headers, cookie, reply).await {
        tracing::warn!(error = %e, "1C exchange: session log");
    }
}

async fn push(
    admin: &Admin,
    query: &str,
    headers: &HeaderMap,
    cookie: &str,
    reply: &Reply,
) -> Result<(), crate::error::AdminError> {
    let db = admin.app.db();
    bystrex_db::catalog::ensure(db).await?;
    let params = Params::parse(query);
    let mode = params.get("mode").unwrap_or_default();
    let login = mode == "checkauth" && reply.status == Status::Success;
    // The new session token is in the second line of the `checkauth` response, otherwise in the cookie.
    let token = if login {
        reply.text.lines().nth(1).map(str::to_owned)
    } else {
        auth::cookie(headers, cookie)
    };
    let mut session = None;
    let mut user_id = None;
    if let Some(token) = token {
        let (id, hash) = session_id(&token);
        if let Some(found) = store::session(db, &hash).await? {
            session = Some(id);
            user_id = Some(found.user_id);
        }
    }
    let status = match reply.status {
        Status::Success => "success",
        Status::Progress => "progress",
        Status::Failure => "failure",
        Status::Raw => "",
    };
    // The order export carries buyer data: the log keeps only its size.
    let exported;
    let message = if login {
        ""
    } else if mode == "query" {
        exported = format!("{} bytes of orders", reply.text.len());
        exported.as_str()
    } else {
        reply.text.trim_end()
    };
    let step = Step {
        session: session.as_deref(),
        user_id,
        mode,
        filename: params.get("filename").unwrap_or_default(),
        status,
        message,
    };
    exchange_log::push(db, &step).await?;
    Ok(())
}
