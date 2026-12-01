//! `/api/iblocks/…`: infoblocks with REST access enabled, their elements
//! (`GetList` with a filter, sorting and pages) and sections.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use bystrex_db::event_log::{self, Entry};
use bystrex_db::getlist::{self, ListParams};
use bystrex_db::{element_write, groups, iblocks, sections};
use serde_json::{json, Map, Value};

use super::{caller, object, ok, reply, ApiError, ApiResult, Caller};
use crate::clean_html::HtmlTrust;
use crate::state::AppState;

/// Permission to read elements.
const READ: char = 'R';
/// Permission to change elements.
const WRITE: char = 'W';
/// Default and maximum number of elements per page.
const PAGE: u64 = 20;
const MAX_PAGE: u64 = 100;

/// An infoblock open to the caller.
struct Access {
    id: i64,
    code: String,
    letter: char,
}

impl Access {
    fn writer(&self) -> bool {
        self.letter >= WRITE
    }
}

async fn access(
    state: &AppState,
    who: &Caller,
    code: &str,
    need: char,
) -> Result<Access, ApiError> {
    let site = state.site().await;
    let open = site
        .project
        .iblocks
        .iter()
        .any(|s| s.header.code == code && s.header.rest);
    let row = match open {
        true => iblocks::by_code(state.db(), code).await?,
        false => None,
    };
    let Some(row) = row else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("infoblock \"{code}\" not found or closed for REST"),
        ));
    };
    let letter = groups::iblock_letter(state.db(), &who.groups, row.id).await?;
    if letter < need {
        return Err(match who.user {
            None => ApiError::new(StatusCode::UNAUTHORIZED, "an API key is required"),
            Some(_) => ApiError::new(
                StatusCode::FORBIDDEN,
                "insufficient rights on the infoblock",
            ),
        });
    }
    Ok(Access {
        id: row.id,
        code: row.code,
        letter,
    })
}

/// `GET /api/iblocks`: infoblocks the caller can read.
pub(super) async fn list_iblocks(State(state): State<AppState>, headers: HeaderMap) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let site = state.site().await;
    let mut out = Vec::new();
    for row in iblocks::list(state.db()).await? {
        let Some(schema) = site
            .project
            .iblocks
            .iter()
            .find(|s| s.header.code == row.code && s.header.rest)
        else {
            continue;
        };
        let letter = groups::iblock_letter(state.db(), &who.groups, row.id).await?;
        if letter >= READ {
            out.push(json!({
                "ID": row.id,
                "CODE": row.code,
                "NAME": row.name,
                "IBLOCK_TYPE_ID": schema.header.type_id,
                "RIGHT": letter.to_string(),
            }));
        }
    }
    ok(&json!(out))
}

/// A key referencing a field of another infoblock (`PROPERTY_BRAND.NAME`).
fn linked(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(k, v)| k.contains('.') || linked(v)),
        Value::Array(items) => items.iter().any(linked),
        _ => false,
    }
}

fn json_param(query: &HashMap<String, String>, key: &str) -> Result<Option<Value>, ApiError> {
    let Some(text) = query.get(key).filter(|t| !t.trim().is_empty()) else {
        return Ok(None);
    };
    match serde_json::from_str(text) {
        Ok(v @ Value::Object(_)) if !linked(&v) => Ok(Some(v)),
        Ok(Value::Object(_)) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("{key}: linked element fields are not available through the API"),
        )),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("{key}: a JSON object is required"),
        )),
    }
}

/// A filter with mandatory conditions: its own infoblock, and only active ones for a reader.
fn scoped(mut filter: Map<String, Value>, access: &Access) -> Map<String, Value> {
    filter.insert("IBLOCK_ID".into(), json!(access.id));
    if !access.writer() {
        filter.insert("ACTIVE".into(), json!("Y"));
        filter.insert("ACTIVE_DATE".into(), json!("Y"));
    }
    filter
}

/// `GET …/elements?filter={…}&order={…}&select=ID,NAME&page=1&limit=20`.
pub(super) async fn list(
    State(state): State<AppState>,
    Path(code): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, READ).await?;
    let filter = match json_param(&query, "filter")? {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let select: Vec<String> = query
        .get("select")
        .map(|s| {
            s.split(',')
                .map(|f| f.trim().to_owned())
                .filter(|f| !f.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if select.iter().any(|f| f.contains('.')) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "select: linked element fields are not available through the API",
        ));
    }
    let number = |key: &str, default: u64| {
        query
            .get(key)
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(default)
    };
    let params = ListParams {
        order: json_param(&query, "order")?,
        filter: scoped(filter, &access),
        nav: Some(json!({
            "nPageSize": number("limit", PAGE).min(MAX_PAGE),
            "iNumPage": number("page", 1),
        })),
        select,
        ..ListParams::default()
    };
    let result = getlist::list(state.db(), &params)
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_REQUEST, e.to_string()))?;
    ok(&json!({ "rows": result.rows, "nav": result.nav }))
}

/// `GET …/elements/{id}`.
pub(super) async fn one(
    State(state): State<AppState>,
    Path((code, id)): Path<(String, i64)>,
    headers: HeaderMap,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, READ).await?;
    let mut filter = Map::new();
    filter.insert("ID".into(), json!(id));
    let params = ListParams {
        filter: scoped(filter, &access),
        ..ListParams::default()
    };
    let row = getlist::list(state.db(), &params)
        .await?
        .rows
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "element not found"))?;
    ok(&Value::Object(row))
}

async fn log(state: &AppState, who: &Caller, action: &str, id: i64, access: &Access) {
    let entry = Entry {
        user_id: who.user,
        module: "iblock",
        action,
        object_kind: "element",
        object_id: id.to_string(),
        description: format!("REST API, infoblock {}", access.code),
    };
    if let Err(error) = event_log::push(state.db(), &entry).await {
        tracing::error!(%error, "REST API log record");
    }
}

/// Element write errors: the previous system joins them with `<br>`.
fn rejected(message: &str) -> ApiError {
    let errors = message
        .split("<br>")
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    ApiError::list(StatusCode::UNPROCESSABLE_ENTITY, errors)
}

/// The element belongs to the infoblock, otherwise 404.
async fn owned(state: &AppState, access: &Access, id: i64) -> Result<(), ApiError> {
    match element_write::iblock_code_of(state.db(), id).await? {
        Some(code) if code == access.code => Ok(()),
        _ => Err(ApiError::new(StatusCode::NOT_FOUND, "element not found")),
    }
}

/// HTML sent with an API key is sanitized unless the key belongs to an administrator.
fn html_trust(who: &Caller) -> HtmlTrust {
    if who.groups.contains(&groups::ADMINS) {
        HtmlTrust::Raw
    } else {
        HtmlTrust::Clean
    }
}

/// `POST …/elements`: fields as in `CIBlockElement::Add`.
pub(super) async fn create(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, WRITE).await?;
    let mut fields = object(&body)?;
    fields.remove("ID");
    fields.insert("IBLOCK_ID".into(), json!(access.id));
    match state.save_element_as(None, fields, html_trust(&who)).await {
        Ok(Some(id)) => {
            log(&state, &who, "element.add", id, &access).await;
            Ok(reply(StatusCode::CREATED, &json!({ "ID": id })))
        }
        Ok(None) => Err(ApiError::internal("element not added")),
        Err(message) => Err(rejected(&message)),
    }
}

/// `PATCH …/elements/{id}`: the given fields, as in `CIBlockElement::Update`.
pub(super) async fn update(
    State(state): State<AppState>,
    Path((code, id)): Path<(String, i64)>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, WRITE).await?;
    owned(&state, &access, id).await?;
    let mut fields = object(&body)?;
    fields.remove("ID");
    fields.remove("IBLOCK_ID");
    match state
        .save_element_as(Some(id), fields, html_trust(&who))
        .await
    {
        Ok(Some(_)) => {
            log(&state, &who, "element.update", id, &access).await;
            ok(&json!({ "ID": id }))
        }
        Ok(None) => Err(ApiError::new(StatusCode::NOT_FOUND, "element not found")),
        Err(message) => Err(rejected(&message)),
    }
}

/// `DELETE …/elements/{id}`.
pub(super) async fn remove(
    State(state): State<AppState>,
    Path((code, id)): Path<(String, i64)>,
    headers: HeaderMap,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, WRITE).await?;
    owned(&state, &access, id).await?;
    state.delete_element(id).await.map_err(|m| rejected(&m))?;
    log(&state, &who, "element.delete", id, &access).await;
    Ok(reply(StatusCode::OK, &json!({ "ID": id })))
}

/// `GET …/sections`: the section tree; a reader gets no inactive branches.
pub(super) async fn sections(
    State(state): State<AppState>,
    Path(code): Path<String>,
    headers: HeaderMap,
) -> ApiResult {
    let who = caller(&state, &headers).await?;
    let access = access(&state, &who, &code, READ).await?;
    let mut out = Vec::new();
    let mut hidden_below: Option<usize> = None;
    for (s, depth) in sections::tree(state.db(), access.id).await? {
        if hidden_below.is_some_and(|d| depth > d) {
            continue;
        }
        hidden_below = None;
        if !s.active && !access.writer() {
            hidden_below = Some(depth);
            continue;
        }
        out.push(json!({
            "ID": s.id,
            "IBLOCK_SECTION_ID": s.parent_id,
            "CODE": s.code,
            "NAME": s.name,
            "XML_ID": s.xml_id,
            "SORT": s.sort,
            "ACTIVE": if s.active { "Y" } else { "N" },
            "DEPTH_LEVEL": depth + 1,
            "DESCRIPTION": s.description,
            "SECTION_PAGE_URL": s.url,
        }));
    }
    ok(&json!(out))
}
