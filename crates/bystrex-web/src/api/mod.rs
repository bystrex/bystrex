//! REST API: `/api/…`, JSON responses.
//!
//! The key is the `Authorization: Bearer bx_…` header (issued in the admin);
//! the request runs with the permissions of the key owner's groups. Without a key, the permissions of the
//! "All users" group apply. An infoblock is available only if "REST access" is enabled
//! in its settings: reading needs permission `R`, writing needs `W`. Readers see only
//! active elements and sections.

mod iblocks;

use std::net::IpAddr;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use bystrex_db::{api_keys, groups, users};
use serde_json::{json, Map, Value};

use crate::security::ClientIp;
use crate::state::AppState;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/iblocks", get(iblocks::list_iblocks))
        .route(
            "/iblocks/{code}/elements",
            get(iblocks::list).post(iblocks::create),
        )
        .route(
            "/iblocks/{code}/elements/{id}",
            get(iblocks::one)
                .patch(iblocks::update)
                .delete(iblocks::remove),
        )
        .route("/iblocks/{code}/sections", get(iblocks::sections))
        .route("/forms/{code}", get(form).post(send))
        .fallback(|| async { ApiError::new(StatusCode::NOT_FOUND, "no such API method") })
}

/// An API error: status and `{"error": "…"}` or `{"errors": […]}`.
pub(crate) struct ApiError(StatusCode, Value);

impl ApiError {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self(status, json!({ "error": message.into() }))
    }

    pub(crate) fn list(status: StatusCode, errors: Vec<String>) -> Self {
        Self(status, json!({ "errors": errors }))
    }

    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(%error, "REST API error");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
    }
}

impl From<bystrex_db::DbError> for ApiError {
    fn from(error: bystrex_db::DbError) -> Self {
        Self::internal(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        reply(self.0, &self.1)
    }
}

pub(crate) type ApiResult = Result<Response, ApiError>;

pub(crate) fn reply(status: StatusCode, body: &Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        body.to_string(),
    )
        .into_response()
}

pub(crate) fn ok(body: &Value) -> ApiResult {
    Ok(reply(StatusCode::OK, body))
}

/// The request body is a JSON object.
pub(crate) fn object(body: &Bytes) -> Result<Map<String, Value>, ApiError> {
    match serde_json::from_slice(body) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "the request body must be a JSON object",
        )),
        Err(e) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("the request body is not JSON: {e}"),
        )),
    }
}

/// Who is asking: the key owner or an anonymous user.
pub(crate) struct Caller {
    pub user: Option<i64>,
    pub groups: Vec<i64>,
}

pub(crate) async fn caller(state: &AppState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return Ok(Caller {
            user: None,
            groups: vec![groups::EVERYONE],
        });
    };
    let key = value
        .to_str()
        .ok()
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();
    let db = state.db();
    let Some(user) = api_keys::authenticate(db, key).await? else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "the API key is invalid or revoked",
        ));
    };
    Ok(Caller {
        user: Some(user),
        groups: users::active_groups(db, user).await?,
    })
}

/// The form description: fields, types, options, for a custom frontend.
async fn form(State(state): State<AppState>, Path(code): Path<String>) -> ApiResult {
    let site = state.site().await;
    let form = site
        .project
        .forms
        .get(&code)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "form not found"))?;
    ok(&json!({
        "code": code,
        "name": form.name,
        "button": form.button(),
        "success": form.success(),
        "fields": form.fields,
    }))
}

/// Form values from JSON: a string, number, flag or array of strings.
fn pairs(body: &Map<String, Value>) -> Vec<(String, String)> {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "Y".into(),
        Value::Bool(false) => "N".into(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let mut out = Vec::new();
    for (key, value) in body {
        match value {
            Value::Array(items) => out.extend(items.iter().map(|v| (key.clone(), text(v)))),
            other => out.push((key.clone(), text(other))),
        }
    }
    out
}

/// Form submission: as from a page, with validation, result, mail and event.
async fn send(
    State(state): State<AppState>,
    Path(code): Path<String>,
    client: Option<Extension<ClientIp>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let site = state.site().await;
    let form = site
        .project
        .forms
        .get(&code)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "form not found"))?;
    let values = pairs(&object(&body)?);
    let ip: Option<IpAddr> = client.and_then(|Extension(ClientIp(ip))| ip);
    match crate::forms::accept(&state, &site, &code, form, ip, &values, who.user).await {
        Ok(id) => Ok(reply(
            StatusCode::CREATED,
            &json!({ "result_id": id, "message": form.success() }),
        )),
        Err(errors) => Err(ApiError::list(StatusCode::UNPROCESSABLE_ENTITY, errors)),
    }
}
