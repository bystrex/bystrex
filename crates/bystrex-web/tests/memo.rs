#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Read results kept in memory with the page cache off: a data change shows
//! at once, and requests that only look alike do not share a page.

mod common;

use std::time::Duration;

use axum::http::StatusCode;
use bystrex_web::{AppState, Mode};
use common::{get, TestSite};

const PAGE: &str = "/news/company/2026/new-office-opening/";
/// Longer than the pause after a data change during which nothing is kept.
const SETTLE: Duration = Duration::from_millis(1100);

async fn settled(site: &TestSite) -> AppState {
    let state = site.state(Mode::Serve).await;
    tokio::time::sleep(SETTLE).await;
    state
}

async fn body(state: &AppState, url: &str) -> String {
    let reply = get(state, url).await;
    assert_eq!(reply.status, StatusCode::OK, "{url}\n{}", reply.body);
    reply.body
}

#[tokio::test(flavor = "multi_thread")]
async fn a_data_change_shows_at_once() {
    let site = TestSite::new().await;
    let state = settled(&site).await;
    for url in [PAGE, "/news/", "/"] {
        body(&state, url).await;
        body(&state, url).await;
    }
    sqlx::query("UPDATE elements SET name = 'Renamed office' WHERE code = 'new-office-opening'")
        .execute(site.db.write())
        .await
        .unwrap();
    assert!(body(&state, PAGE).await.contains("Renamed office"));
    assert!(body(&state, "/news/").await.contains("Renamed office"));
}

/// Attack: a request whose query only decodes to the same text as another's
/// must not seed the page served for that other address.
#[tokio::test(flavor = "multi_thread")]
async fn look_alike_queries_do_not_share_a_page() {
    let site = TestSite::new().await;
    let schema = std::fs::read_to_string(site.root().join("schema/news.toml")).unwrap();
    site.write(
        "schema/news.toml",
        &schema.replace("page_size = 10", "page_size = 1"),
    );
    let expected = body(&site.state(Mode::Serve).await, "/news/?page=2").await;
    let first = body(&site.state(Mode::Serve).await, "/news/").await;
    assert_ne!(first, expected, "the list has a second page");

    let state = settled(&site).await;
    for (seed, target) in [
        // Same parameters, but the page number is read from the raw query.
        ("/news/?pag%65=2", "/news/?page=2"),
        // Same decoded query text, different parameters.
        ("/news/?x=%26page%3D2", "/news/?x=&page=2"),
    ] {
        let seeded = body(&state, seed).await;
        body(&state, seed).await;
        assert!(seeded != expected, "{seed} shows the first page");
        assert!(body(&state, target).await == expected, "{target}");
    }
}
