#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The page cache: hits, dropping on data and file changes, no stale reads
//! under concurrent writes, and no sharing of a visitor's own page.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use bystrex_web::page_cache::HEADER;
use bystrex_web::{router, AppState, Mode};
use common::TestSite;
use http_body_util::BodyExt;
use tower::ServiceExt;

const PAGE: &str = "/news/company/2026/new-office-opening/";
/// Longer than the pause after a data change during which nothing is stored.
const SETTLE: Duration = Duration::from_millis(1100);

async fn fetch(
    state: &AppState,
    path: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, String, String) {
    let mut request = Request::get(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let how = response
        .headers()
        .get(HEADER)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, how, String::from_utf8_lossy(&bytes).into_owned())
}

async fn rename(site: &TestSite, name: &str) {
    sqlx::query("UPDATE elements SET name = ? WHERE code = 'new-office-opening'")
        .bind(name)
        .execute(site.db.write())
        .await
        .unwrap();
}

async fn cached_site() -> (TestSite, AppState) {
    let site = TestSite::new().await;
    let config = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &config.replace("pages = false", "pages = true"),
    );
    let state = site.state(Mode::Serve).await;
    tokio::time::sleep(SETTLE).await;
    (site, state)
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_requests_hit_and_a_data_change_drops_the_page() {
    let (site, state) = cached_site().await;

    let (status, how, body) = fetch(&state, PAGE, &[]).await;
    assert_eq!((status, how.as_str()), (StatusCode::OK, "miss"), "{body}");
    assert!(body.contains("New office opening"));
    let (_, how, again) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "hit");
    assert_eq!(again, body);

    // Compressed variants are kept apart and served compressed.
    let (_, how, _) = fetch(&state, PAGE, &[("accept-encoding", "gzip")]).await;
    assert_eq!(how, "miss");
    let (_, how, _) = fetch(&state, PAGE, &[("accept-encoding", "gzip")]).await;
    assert_eq!(how, "hit");

    // A write to a page's data drops it at once.
    rename(&site, "Renamed office").await;
    let (_, how, body) = fetch(&state, PAGE, &[]).await;
    assert_ne!(how, "hit");
    assert!(body.contains("Renamed office"), "{body}");

    // Journal and queue writes do not drop the cache.
    tokio::time::sleep(SETTLE).await;
    fetch(&state, PAGE, &[]).await;
    sqlx::query("INSERT INTO event_log (module, action) VALUES ('test', 'visit')")
        .execute(site.db.write())
        .await
        .unwrap();
    let (_, how, _) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "hit");

    // A reload of the site files drops it too.
    state.reload().await.unwrap();
    let (_, how, _) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "miss");
}

/// Attack: a visitor with their own cookie or credentials must not get a
/// page cached for someone else, nor seed the cache with theirs.
#[tokio::test(flavor = "multi_thread")]
async fn own_cookies_and_credentials_are_never_cached() {
    let (_site, state) = cached_site().await;
    for headers in [
        [("cookie", "BYSTREX_ADMIN=forged")],
        [("cookie", "BYSTREX_SALE_UID=someone")],
        [("authorization", "Basic YTpi")],
    ] {
        for _ in 0..2 {
            let (_, how, _) = fetch(&state, PAGE, &headers).await;
            assert_eq!(how, "", "{headers:?}");
        }
    }
    // Errors and POST answers are not stored either.
    for _ in 0..2 {
        let (status, how, _) = fetch(&state, "/no-such-page/", &[]).await;
        assert_eq!((status, how.as_str()), (StatusCode::NOT_FOUND, "pass"));
    }
}

/// Mixed reads and writes: no reader ever sees a version older than the last
/// one committed before its request started.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_stale_reads_under_concurrent_writes() {
    let (site, state) = cached_site().await;
    let site = Arc::new(site);
    let committed = Arc::new(AtomicU64::new(0));
    let done = Arc::new(AtomicBool::new(false));
    rename(&site, "Office v0 ").await;

    let writer = {
        let (site, committed, done) = (site.clone(), committed.clone(), done.clone());
        tokio::spawn(async move {
            for version in 1..=40u64 {
                rename(&site, &format!("Office v{version} ")).await;
                committed.store(version, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            done.store(true, Ordering::SeqCst);
        })
    };
    let mut readers = Vec::new();
    for _ in 0..8 {
        let (state, committed, done) = (state.clone(), committed.clone(), done.clone());
        readers.push(tokio::spawn(async move {
            let mut reads = 0;
            while !done.load(Ordering::SeqCst) {
                let floor = committed.load(Ordering::SeqCst);
                let (_, _, body) = fetch(&state, PAGE, &[]).await;
                let seen: u64 = body
                    .split("Office v")
                    .nth(1)
                    .map(|rest| {
                        rest.chars()
                            .take_while(char::is_ascii_digit)
                            .collect::<String>()
                    })
                    .and_then(|n| n.parse().ok())
                    .expect("version on the page");
                assert!(
                    seen >= floor,
                    "stale read: saw v{seen} after v{floor} was committed"
                );
                reads += 1;
            }
            reads
        }));
    }
    writer.await.unwrap();
    let mut reads = 0;
    for reader in readers {
        reads += reader.await.unwrap();
    }
    assert!(reads > 40, "{reads}");

    // Once writes stop, the page is cached again.
    tokio::time::sleep(SETTLE).await;
    fetch(&state, PAGE, &[]).await;
    let (_, how, body) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "hit");
    assert!(body.contains("Office v40 "));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cache_is_off_by_default_and_in_dev() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    let (_, how, _) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "");
    let config = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &config.replace("pages = false", "pages = true"),
    );
    let state = site.state(Mode::Dev).await;
    let (_, how, _) = fetch(&state, PAGE, &[]).await;
    assert_eq!(how, "");
}
