//! Web forms on the site: the `bx:form` block outputs a form from `forms/<code>.toml`,
//! the form is POSTed to the same page.
//!
//! Success means saving the result, the `FORM_FILLING_<CODE>` mail, the
//! `after:form.result.add` event and a 303 redirect to `?WEB_FORM_ID=<code>&formresult=addok`
//! (the address as in 1C-Bitrix). Errors give the same page with error texts
//! and entered values: they are in the `bx_form` page variable.

use std::net::IpAddr;

use axum::http::{header, HeaderMap};
use bystrex_core::forms::FormDef;
use serde_json::{json, Value as Json};

use crate::site::Site;
use crate::state::AppState;

/// The page variable with the form state.
pub const CTX_KEY: &str = "bx_form";
/// The hidden field with the form code.
pub const FORM_FIELD: &str = "WEB_FORM_ID";
/// A honeypot field: people neither see nor fill it.
pub const HONEYPOT: &str = "bx_hp";
const DONE: &str = "addok";

/// How the submission ended.
pub(crate) enum Outcome {
    /// Go to an address (303).
    Redirect(String),
    /// Show the page with errors: the value for `bx_form`.
    Invalid(Json),
    /// The request is rejected: show 403 with a text.
    Rejected(&'static str),
}

/// Form field pairs, if the request is a web form submission with a known code.
pub(crate) fn posted(
    site: &Site,
    headers: &HeaderMap,
    body: &[u8],
) -> Option<Vec<(String, String)>> {
    let urlencoded = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
    if !urlencoded {
        return None;
    }
    let pairs = crate::router::query_params(Some(&String::from_utf8_lossy(body)));
    let code = value(&pairs, FORM_FIELD)?;
    site.project.forms.contains_key(code).then_some(pairs)
}

fn value<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// The request came from a foreign site: an Origin header with another host.
pub(crate) fn foreign_origin(headers: &HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    // The browser itself marks a request from a foreign site.
    let fetch_site = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok());
    if fetch_site == Some("cross-site") {
        return true;
    }
    match (origin, host) {
        // `null` means a sandbox or a local file: not this site.
        (Some("null"), _) => true,
        (Some(origin), Some(host)) => {
            let origin_host = origin.split_once("://").map_or(origin, |(_, rest)| rest);
            origin_host != host
        }
        (Some(_), None) => true,
        _ => false,
    }
}

fn done_url(path: &str, code: &str) -> String {
    // The form code is ASCII letters, digits, `_` and `-`: nothing to encode.
    // A path `//foreign.site` would turn the redirect into an open one.
    let path = bystrex_core::urlmask::same_site_path(path);
    format!("{path}?{FORM_FIELD}={code}&formresult={DONE}")
}

/// Handles a form submission on page `path`.
pub(crate) async fn submit(
    state: &AppState,
    site: &Site,
    path: &str,
    headers: &HeaderMap,
    ip: Option<IpAddr>,
    pairs: &[(String, String)],
) -> Outcome {
    if foreign_origin(headers) {
        if let Some(ip) = ip {
            state
                .intrusion(ip, "form.origin", "the form was sent from another site")
                .await;
        }
        return Outcome::Rejected("The form was sent from another site.");
    }
    let code = value(pairs, FORM_FIELD).unwrap_or_default().to_owned();
    let Some(form) = site.project.forms.get(&code) else {
        return Outcome::Rejected("Form not found.");
    };
    // The honeypot is filled, so it is a bot: respond as usual without saving anything.
    if value(pairs, HONEYPOT).is_some_and(|v| !v.is_empty()) {
        tracing::info!(form = %code, "form submission by a robot discarded");
        return Outcome::Redirect(done_url(path, &code));
    }
    match accept(state, site, &code, form, ip, pairs, None).await {
        Ok(_) => Outcome::Redirect(done_url(path, &code)),
        Err(errors) => Outcome::Invalid(invalid(&code, form, pairs, errors)),
    }
}

/// Accepting a filled form, from a page and from the REST API: rate limiting,
/// validation, the result in the database, the mail and the `after:form.result.add` event.
/// `Ok` is the result number, `Err` holds error texts for the visitor.
pub(crate) async fn accept(
    state: &AppState,
    site: &Site,
    code: &str,
    form: &FormDef,
    ip: Option<IpAddr>,
    pairs: &[(String, String)],
    user_id: Option<i64>,
) -> Result<i64, Vec<String>> {
    let limit = site.project.config.security.form_limit;
    if !state.allow("form", ip, limit).await {
        return Err(vec![
            "Too many submissions from your address. Try again in a minute.".to_owned(),
        ]);
    }
    let input = |field: &str| -> Vec<String> {
        pairs
            .iter()
            .filter(|(k, _)| k == field || k.strip_suffix("[]") == Some(field))
            .map(|(_, v)| v.clone())
            .collect()
    };
    let fields = form.validate(input)?;
    match bystrex_db::forms::add(state.db(), code, form, &fields, user_id).await {
        Ok((id, _mail)) => {
            state.0.mail_notify.notify_one();
            let data = json!({ "form": code, "result_id": id, "fields": fields });
            if let Err(error) = state.emit_after("after:form.result.add", &data).await {
                tracing::error!(%error, form = %code, "the form event was not queued");
            }
            Ok(id)
        }
        Err(error) => {
            tracing::error!(%error, form = %code, "the form result was not saved");
            Err(vec!["Could not save the form, try again later.".to_owned()])
        }
    }
}

fn invalid(code: &str, form: &FormDef, pairs: &[(String, String)], errors: Vec<String>) -> Json {
    let mut values = serde_json::Map::new();
    for f in &form.fields {
        let all: Vec<Json> = pairs
            .iter()
            .filter(|(k, _)| *k == f.code || k.strip_suffix("[]") == Some(f.code.as_str()))
            .map(|(_, v)| Json::from(v.as_str()))
            .collect();
        values.insert(f.code.clone(), Json::Array(all));
    }
    json!({ "code": code, "errors": errors, "values": values })
}

/// The form state after the `?WEB_FORM_ID=<code>&formresult=addok` redirect.
pub(crate) fn page_state(params: &[(String, String)]) -> Option<Json> {
    let code = value(params, FORM_FIELD)?;
    (value(params, "formresult") == Some(DONE)).then(|| json!({ "code": code, "done": true }))
}

/// `bx:form` block data: fields with current values, errors and the success flag.
pub(crate) fn block_data(code: &str, form: &FormDef, page: Option<&Json>) -> Json {
    let page = page.filter(|p| p["code"] == code);
    let done = page.is_some_and(|p| p["done"] == true);
    let errors = page.map_or(Json::Array(Vec::new()), |p| p["errors"].clone());
    let fields: Vec<Json> = form
        .fields
        .iter()
        .map(|f| {
            let sent = page.and_then(|p| p["values"][&f.code].as_array());
            let values: Vec<Json> = match sent {
                Some(values) => values.clone(),
                None => f.default.iter().map(|d| Json::from(d.as_str())).collect(),
            };
            json!({
                "code": f.code,
                "title": f.title,
                "type": f.kind.as_str(),
                "required": f.required,
                "options": f.options,
                "value": values.first().cloned().unwrap_or_else(|| "".into()),
                "values": values,
            })
        })
        .collect();
    json!({
        "form": {
            "code": code,
            "name": form.name,
            "button": form.button(),
            "success": form.success(),
            "id_field": FORM_FIELD,
            "honeypot": HONEYPOT,
        },
        "fields": fields,
        "errors": errors,
        "done": done,
    })
}
