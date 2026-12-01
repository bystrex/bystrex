#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Proactive protection: the stop list, the address behind a proxy, the form submission rate,
//! security headers and the "Intrusion log".

mod common;

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use bystrex_db::event_log;
use bystrex_db::stop_list::{self, RuleInput};
use bystrex_web::{router, AppState, Mode};
use common::TestSite;
use tower::ServiceExt;

/// A request from address `peer`, as the server sees it.
async fn from(
    state: &AppState,
    peer: &str,
    request: axum::http::request::Builder,
    body: &str,
) -> (StatusCode, axum::http::HeaderMap) {
    let mut request = request.body(Body::from(body.to_owned())).unwrap();
    let addr: SocketAddr = format!("{peer}:50000").parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(addr));
    let response = router(state.clone()).oneshot(request).await.unwrap();
    (response.status(), response.headers().clone())
}

fn config(site: &TestSite, extra: &str) {
    let path = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("[security]").unwrap();
    std::fs::write(&path, format!("{}{extra}", &text[..start])).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_list_proxy_and_form_limit() {
    let site = TestSite::new().await;
    config(
        &site,
        "[security]\ntrusted_proxies = [\"127.0.0.1\"]\nform_limit = 2\n",
    );
    let state = site.state(Mode::Serve).await;

    // Security headers on site pages.
    let (status, headers) = from(&state, "198.51.100.1", Request::get("/"), "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "SAMEORIGIN");

    // A subnet in the stop list: 403 both directly and through a trusted proxy.
    stop_list::save(
        &site.db,
        None,
        &RuleInput {
            net: "203.0.113.0/24".into(),
            active: true,
            ..RuleInput::default()
        },
    )
    .await
    .unwrap();
    state.reload_stop_list().await;
    let (status, _) = from(&state, "203.0.113.9", Request::get("/"), "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let proxied = Request::get("/news/").header("x-forwarded-for", "203.0.113.10");
    let (status, _) = from(&state, "127.0.0.1", proxied, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A header from a non-proxy is not read: the connection address decides.
    let spoofed = Request::get("/").header("x-forwarded-for", "198.51.100.1");
    let (status, _) = from(&state, "203.0.113.11", spoofed, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = from(&state, "198.51.100.2", Request::get("/"), "").await;
    assert_eq!(status, StatusCode::OK);

    // An expired rule does not apply.
    stop_list::save(
        &site.db,
        Some(1),
        &RuleInput {
            net: "203.0.113.0/24".into(),
            active: true,
            active_to: Some("2000-01-01 00:00:00".into()),
            ..RuleInput::default()
        },
    )
    .await
    .unwrap();
    state.reload_stop_list().await;
    let (status, _) = from(&state, "203.0.113.9", Request::get("/"), "").await;
    assert_eq!(status, StatusCode::OK);

    // Form submission rate: the third per minute from an address is refused, another address may.
    let post =
        || Request::post("/feedback/").header("content-type", "application/x-www-form-urlencoded");
    let body = "WEB_FORM_ID=feedback&NAME=x&EMAIL=a%40b.ru&MESSAGE=hi";
    for _ in 0..2 {
        let (status, _) = from(&state, "198.51.100.5", post(), body).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    }
    let (status, _) = from(&state, "198.51.100.5", post(), body).await;
    assert_eq!(status, StatusCode::OK, "a form with a rate error");
    assert_eq!(
        bystrex_db::forms::count(&site.db, "feedback")
            .await
            .unwrap(),
        2
    );
    let (status, _) = from(&state, "198.51.100.6", post(), body).await;
    assert_eq!(status, StatusCode::SEE_OTHER);

    // The intrusion log: one entry per address and reason.
    let log = event_log::recent_in(&site.db, Some("security"), 50)
        .await
        .unwrap();
    let actions: Vec<(&str, &str)> = log
        .iter()
        .map(|r| (r.action.as_str(), r.object_id.as_str()))
        .collect();
    assert!(
        actions.contains(&("stop_list", "203.0.113.9")),
        "{actions:?}"
    );
    assert!(
        actions.contains(&("stop_list", "203.0.113.10")),
        "{actions:?}"
    );
    assert!(actions.contains(&("form", "198.51.100.5")), "{actions:?}");
    assert_eq!(
        actions
            .iter()
            .filter(|a| **a == ("stop_list", "203.0.113.9"))
            .count(),
        1
    );
}
