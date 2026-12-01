#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Tailwind on the server: `<template>/tailwind.css` is built from the classes of
//! the template and pages, the theme comes from `tailwind.toml`. Attacks: reading files outside
//! the project through a symbolic link, bloating with a huge file, markup in an
//! arbitrary class value, serving the theme settings as a static file.

mod common;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use bystrex_web::{router, AppState, Mode};
use common::{get, TestSite};
use http_body_util::BodyExt;
use tower::ServiceExt;

const CSS: &str = "/local/templates/main/tailwind.css";

async fn fetch(
    state: &AppState,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::get(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .map_or("", |v| v.to_str().unwrap_or_default())
}

#[tokio::test(flavor = "multi_thread")]
async fn css_is_built_from_project_classes() {
    let site = TestSite::new().await;
    site.write(
        "pages/probe.html",
        r#"<div class="grid-cols-7 bg-brand/50">Probe</div>"#,
    );
    let state = site.state(Mode::Serve).await;

    // The template includes the built CSS; there is no browser compiler anymore.
    let page = get(&state, "/").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains(CSS), "{}", page.body);
    assert!(!page.body.contains("tailwind.js"));

    let (status, h, css) = fetch(&state, CSS, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&h, "content-type"), "text/css; charset=utf-8");
    // Template and page classes and the theme color from tailwind.toml.
    assert!(css.contains(".text-brand"), "no template class");
    assert!(css.contains("#c60c30"), "no theme color");
    assert!(css.contains(".grid-cols-7"), "no page class");
    assert!(css.contains("bg-brand"), "no theme color with opacity");
    // Unused utilities do not get into the file.
    assert!(!css.contains(".grid-cols-11"));

    // A repeated request with the same ETag gives 304 without a body.
    let etag = header(&h, "etag").to_owned();
    assert!(etag.starts_with("\"tw-"), "{etag}");
    let (status, h, body) = fetch(&state, CSS, &[("if-none-match", &etag)]).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(header(&h, "etag"), etag);
    assert!(body.is_empty());

    // A foreign ETag gives the full response again.
    let (status, _, _) = fetch(&state, CSS, &[("if-none-match", "\"tw-0\"")]).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_template_and_theme_file_are_not_served() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    for uri in [
        "/local/templates/nope/tailwind.css",
        "/local/templates/..%2Fmain/tailwind.css",
        "/local/templates/main/tailwind.toml",
        "/local/templates/main/TAILWIND.TOML",
    ] {
        let (status, _, _) = fetch(&state, uri, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_theme_falls_back_to_defaults() {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/tailwind.toml",
        "[theme.colors\nbrand = ",
    );
    let state = site.state(Mode::Serve).await;
    assert!(!state.site().await.styles.problems.is_empty());

    // The site works, the CSS is built with the default theme.
    assert_eq!(get(&state, "/").await.status, StatusCode::OK);
    let (status, _, css) = fetch(&state, CSS, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(css.contains(".grid") || css.contains(".flex"), "{css}");
    assert!(!css.contains("#c60c30"));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn attack_symlink_outside_project_is_not_read() {
    let site = TestSite::new().await;
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.html");
    std::fs::write(&secret, r#"<p class="rotate-[17deg]">secret</p>"#).unwrap();
    let pages = site.root().join("pages");
    std::os::unix::fs::symlink(&secret, pages.join("leak.html")).unwrap();
    std::os::unix::fs::symlink(outside.path(), pages.join("leakdir")).unwrap();
    // Theme settings behind a link are not read either.
    let theme = outside.path().join("theme.toml");
    std::fs::write(&theme, "[theme.colors]\nleak = \"#123456\"\n").unwrap();
    let toml = site.root().join("local/templates/main/tailwind.toml");
    std::fs::remove_file(&toml).unwrap();
    std::os::unix::fs::symlink(&theme, &toml).unwrap();
    site.write(
        "pages/leak-user.html",
        r#"<p class="text-leak rotate-[19deg]">x</p>"#,
    );
    let state = site.state(Mode::Serve).await;

    let (status, _, css) = fetch(&state, CSS, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(css.contains("19deg"), "a regular file was not read");
    assert!(
        !css.contains("17deg"),
        "a file outside the project was read"
    );
    assert!(
        !css.contains("#123456"),
        "a theme outside the project was read"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn attack_huge_file_is_skipped() {
    let site = TestSite::new().await;
    let mut big = r#"<p class="rotate-[23deg]">"#.to_owned();
    big.push_str(&"а".repeat(1024 * 1024 + 16));
    site.write("pages/huge.html", &big);
    site.write("pages/small.html", r#"<p class="rotate-[29deg]">x</p>"#);
    let state = site.state(Mode::Serve).await;

    let (status, _, css) = fetch(&state, CSS, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!css.contains("23deg"), "a huge file was read");
    assert!(css.contains("29deg"), "the other files were lost");
}

#[tokio::test(flavor = "multi_thread")]
async fn attack_markup_in_class_value_stays_css() {
    let site = TestSite::new().await;
    site.write(
        "pages/evil.html",
        r#"<p class="content-['</style><script>alert(1)</script>']">x</p>"#,
    );
    let state = site.state(Mode::Serve).await;

    // Whatever gets into the CSS, the browser will not parse it as HTML.
    let (status, h, _) = fetch(&state, CSS, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&h, "content-type"), "text/css; charset=utf-8");
    assert_eq!(header(&h, "x-content-type-options"), "nosniff");
}
