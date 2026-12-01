#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The site from the fixture answers at legacy and new addresses.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

#[tokio::test(flavor = "multi_thread")]
async fn legacy_paths_with_cyrillic_return_200() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;

    // An element at a legacy Cyrillic address.
    let reply = get(&state, "/новости/компания/2026/открытие-нового-офиса/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("New office opening"));
    // SEO from the import, and the canonical address is the new one.
    assert!(reply
        .body
        .contains("<title>New office opening — company news</title>"));
    assert!(reply.body.contains(
        "rel=\"canonical\" href=\"http://localhost:8080/news/company/2026/otkrytie-novogo-ofisa/\""
    ));

    // A section at a legacy Cyrillic address.
    let reply = get(&state, "/новости/компания/").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Year in review"));

    // A legacy address with a parameter in the query string.
    let reply = get(&state, "/news/detail.php?ID=102").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Year in review"));

    // A page from pages/ at a legacy address.
    let reply = get(&state, "/about/index.php").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply
        .body
        .contains("We have been building websites since 2010."));

    // An inactive element is not shown at the legacy address either.
    let reply = get(&state, "/новости/черновик/").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn redirects_by_rule_return_301() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;

    let reply = get(&state, "/company.html").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(reply.location.as_deref(), Some("/about/"));

    // A rule with a tail: /old-news/* → /news/*
    let reply = get(&state, "/old-news/company/2026/").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(reply.location.as_deref(), Some("/news/company/2026/"));

    // Cyrillic in Location is encoded.
    let reply = get(&state, "/old-news/архив/").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        reply.location.as_deref(),
        Some("/news/%D0%B0%D1%80%D1%85%D0%B8%D0%B2/")
    );

    // An address without a trailing slash.
    let reply = get(&state, "/about").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(reply.location.as_deref(), Some("/about/"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_lists_and_blocks_render() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;

    // Home: a page from a file, the menu and a block with the news list.
    let reply = get(&state, "/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("The site is running"));
    assert!(reply.body.contains("href=\"/news/\""));
    assert!(reply.body.contains("New office opening"));
    assert!(!reply.body.contains("Draft"));

    // An infoblock list, section and element at new addresses.
    let reply = get(&state, "/news/").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("New standard adopted"));
    assert!(reply.body.contains("href=\"/news/company/\""));

    let reply = get(&state, "/news/company/").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("<title>Company news — Example</title>"));
    assert!(reply.body.contains("New office opening"));
    assert!(!reply.body.contains("New standard adopted"));

    let reply = get(&state, "/services/audit-sayta/").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Site audit"));

    // The sample site's Markdown page.
    let reply = get(&state, "/about/").await;
    assert_eq!(reply.status, StatusCode::OK);

    // 404 with the theme template.
    let reply = get(&state, "/нет-такой-страницы/").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(reply.body.contains("Page not found"));
    assert!(reply.body.contains("/нет-такой-страницы/"));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_response_has_time_header() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    for path in ["/", "/news/", "/company.html", "/nope/", "/healthz"] {
        let reply = get(&state, path).await;
        let value = reply.time_ms.unwrap_or_else(|| panic!("no title: {path}"));
        assert!(value.parse::<f64>().unwrap() >= 0.0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn before_page_render_handler_changes_and_redirects() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    state
        .bus()
        .on("before:page.render", |mut ctx| async move {
            let path = ctx.data["request"]["path"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            if path == "/contacts/" {
                ctx.redirect = Some("/about/".to_owned());
            } else {
                ctx.data["seo"]["title"] = "Title from a handler".into();
            }
            Ok(ctx)
        })
        .unwrap();

    let reply = get(&state, "/news/").await;
    assert!(reply.body.contains("<title>Title from a handler</title>"));

    let reply = get(&state, "/contacts/").await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(reply.location.as_deref(), Some("/about/"));
}

#[tokio::test(flavor = "multi_thread")]
async fn site_template_serves_static_files_but_not_sources() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;

    // The layout references styles through SITE_TEMPLATE_PATH, as in Bitrix.
    let page = get(&state, "/").await;
    assert!(
        page.body
            .contains("href=\"/local/templates/main/template_styles.css\"")
            || page
                .body
                .contains("href=\"&#x2f;local&#x2f;templates&#x2f;main&#x2f;template_styles.css\""),
        "{}",
        page.body
    );
    let css = get(&state, "/local/templates/main/template_styles.css").await;
    assert_eq!(css.status, StatusCode::OK);

    // Template and component sources are not served.
    for path in [
        "/local/templates/main/layout.html",
        "/local/templates/main/components/bx/menu/.default/template.html",
    ] {
        assert_eq!(
            get(&state, path).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn metrics_are_opt_in() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    assert_eq!(get(&state, "/metrics").await.status, StatusCode::NOT_FOUND);

    let config = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &config.replace("[server]\n", "[server]\nmetrics = true\n"),
    );
    let state = site.state(Mode::Serve).await;
    assert_eq!(get(&state, "/").await.status, StatusCode::OK);
    assert_eq!(get(&state, "/nope/").await.status, StatusCode::NOT_FOUND);
    let reply = get(&state, "/metrics").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply
        .body
        .contains("bystrex_http_requests_total{code=\"2xx\"} 1"));
    assert!(reply
        .body
        .contains("bystrex_http_requests_total{code=\"4xx\"} 1"));
    assert!(reply
        .body
        .contains("bystrex_http_request_duration_seconds_count 2"));
    assert!(reply.body.contains("bystrex_iblock_elements "));
    assert!(!reply.body.contains("bystrex_iblock_elements -1"));
}
