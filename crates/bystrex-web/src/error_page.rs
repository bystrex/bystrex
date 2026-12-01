//! Error pages. Built without theme templates: the theme may be broken.

use std::path::Path;

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::render::{source_fragment, RenderError};

pub fn html(status: StatusCode, body: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn shell(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <style>body{{font:16px/1.5 system-ui,sans-serif;max-width:60rem;margin:3rem auto;\
         padding:0 1rem;color:#1a1a1a}}pre{{background:#f4f4f5;padding:1rem;overflow:auto;\
         border-radius:6px}}h1{{color:#c60c30}}</style></head><body>{body}</body></html>"
    )
}

/// The response to a visitor in production: no details.
pub fn plain(status: StatusCode) -> Response {
    let title = match status {
        StatusCode::NOT_FOUND => "Page not found",
        StatusCode::FORBIDDEN => "Access denied",
        _ => "Server error",
    };
    let body = format!("<h1>{}</h1><p>{title}</p>", status.as_u16());
    html(status, shell(title, &body))
}

pub fn message(status: StatusCode, text: &str) -> Response {
    let body = format!("<h1>{}</h1><p>{}</p>", status.as_u16(), escape(text));
    html(status, shell(&status.as_u16().to_string(), &body))
}

/// Dev mode: file, line, code snippet and a ready block to paste into an AI agent.
pub fn dev_template_error(root: &Path, url: &str, error: &RenderError) -> Response {
    let fragment = source_fragment(root, error).unwrap_or_default();
    let place = match (&error.file, error.line) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        (Some(file), None) => file.clone(),
        _ => "template".to_owned(),
    };
    let prompt = format!(
        "Bystrex template error while opening {url}\n\
         File: {place}\n\
         Error: {}\n\n{fragment}\n\
         Fix the template and check it with `bystrex check`.",
        error.message
    );
    let body = format!(
        "<h1>Template error</h1><p><b>{}</b></p><p>{}</p><pre>{}</pre>\
         <h2>For the AI agent</h2><pre>{}</pre>",
        escape(&place),
        escape(&error.message),
        escape(&fragment),
        escape(&prompt)
    );
    html(
        StatusCode::INTERNAL_SERVER_ERROR,
        shell("Template error", &body),
    )
}
