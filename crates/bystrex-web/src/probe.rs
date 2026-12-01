//! A request to the site without a network: for MCP (`render_page`) and checks.

use std::time::Instant;

use axum::body::Body;
use axum::http::{header, Request};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::Serialize;
use tower::ServiceExt;

use crate::error::WebError;
use crate::state::AppState;

/// The maximum response body size the probe reads.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// What is encoded in the path: Cyrillic and spaces, as in the browser address bar.
const PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>');

/// The site response to GET: status, time, headers and body.
#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    pub status: u16,
    pub elapsed_ms: f64,
    pub content_type: Option<String>,
    /// Where the redirect leads (`Location`).
    pub location: Option<String>,
    pub body: String,
}

/// Performs GET on a site path (`/news/?PAGEN_1=2`) through the same router as the server.
pub async fn probe(state: &AppState, path: &str) -> Result<Probe, WebError> {
    let path = utf8_percent_encode(path, PATH).to_string();
    let path = if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    };
    let request = Request::get(path.as_str())
        .header(header::HOST, "localhost")
        .body(Body::empty())
        .map_err(|e| WebError::Request(e.to_string()))?;
    let started = Instant::now();
    let Ok(response) = crate::router(state.clone()).oneshot(request).await;
    let text = |name: header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let (status, content_type, location) = (
        response.status().as_u16(),
        text(header::CONTENT_TYPE),
        text(header::LOCATION),
    );
    let bytes = axum::body::to_bytes(response.into_body(), MAX_BODY)
        .await
        .map_err(|e| WebError::Request(e.to_string()))?;
    Ok(Probe {
        status,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        content_type,
        location,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    })
}
