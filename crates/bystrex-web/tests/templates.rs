#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `news.list` and `news.detail` template data against the
//! `fixtures/compat/template-data.json` cases. The data set is
//! `fixtures/template-site.json`: the same records in the open migration format.

mod common;
mod reference;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

use bystrex_core::Project;
use bystrex_db::Db;
use bystrex_web::compat::{component, PageRequest};
use reference::{diff, fixture, given, site};
use serde_json::{json, Value};

async fn run(db: &Db, project: &Project, name: &str, path: &str, query: &str) -> Value {
    let request = PageRequest {
        path,
        query,
        post: "",
    };
    let data = component(db, project, None, name, &given(name), &request)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("{name}: no data"));
    data.result
}

#[tokio::test]
async fn news_list_matches_reference() {
    let (_dir, db, project) = site().await;
    let got = run(&db, &project, "news.list", "/news/", "").await;
    let want = &fixture()["components"]["news.list"]["result"];
    let mut out = Vec::new();
    diff("", want, &got, &mut out);
    assert!(out.is_empty(), "news.list mismatches:\n{}", out.join("\n"));

    // Edit links are the element form address without a token in the link itself.
    let edit = got["ITEMS"][0]["EDIT_LINK"].as_str().unwrap();
    assert!(
        edit.contains("IBLOCK_ID=1&type=news&ID=101&lang=ru&bxpublic=Y"),
        "{edit}"
    );
    let delete = got["ITEMS"][0]["DELETE_LINK"].as_str().unwrap();
    assert!(delete.contains("action=delete"), "{delete}");
}

#[tokio::test]
async fn news_detail_matches_reference() {
    let (_dir, db, project) = site().await;
    let got = run(
        &db,
        &project,
        "news.detail",
        "/news/akciya-skidki-2026/",
        "",
    )
    .await;
    let want = &fixture()["components"]["news.detail"]["result"];
    let mut out = Vec::new();
    diff("", want, &got, &mut out);
    assert!(
        out.is_empty(),
        "news.detail mismatches:\n{}",
        out.join("\n")
    );
}

#[tokio::test]
async fn detail_of_missing_or_inactive_element_is_none() {
    let (_dir, db, project) = site().await;
    let request = PageRequest {
        path: "/news/x/",
        query: "",
        post: "",
    };
    for (key, value) in [
        ("ELEMENT_CODE", json!("net-takogo")),
        // A non-numeric ID means "not found", not a search by code or expression.
        ("ELEMENT_ID", json!("101 OR 1=1")),
    ] {
        let mut params = given("news.detail");
        params.insert("ELEMENT_CODE".into(), json!(""));
        params.insert(key.into(), value);
        let data = component(&db, &project, None, "news.detail", &params, &request)
            .await
            .unwrap();
        assert!(data.is_none(), "{key}");
    }
}

/// Attack: markup in the name, the page address and the query string do not get into
/// HTML unescaped; navigation links only to a path of this site.
#[tokio::test]
async fn hostile_input_is_escaped() {
    let (_dir, db, project) = site().await;
    let mut params = given("news.list");
    params.insert("NEWS_COUNT".into(), json!(1));
    params.insert("PAGER_TITLE".into(), json!("<script>alert(1)</script>"));
    let request = PageRequest {
        path: "//evil.example/news/",
        query: "q=\"><script>x</script>&PAGEN_1=2&sessid=secret&PHPSESSID=s",
        post: "",
    };
    let data = component(&db, &project, None, "news.list", &params, &request)
        .await
        .unwrap()
        .unwrap();
    let nav = data.result["NAV_STRING"].as_str().unwrap();
    assert!(!nav.contains("<script>"), "{nav}");
    assert!(!nav.contains("//evil.example"), "{nav}");
    assert!(nav.contains("&quot;&gt;&lt;script&gt;"), "{nav}");
    // The token and session do not go into page links; the query string is escaped.
    assert!(
        !nav.contains("secret") && !nav.contains("PHPSESSID"),
        "{nav}"
    );
    let query = data.result["NAV_RESULT"]["NavQueryString"]
        .as_str()
        .unwrap();
    assert_eq!(query, "q=&quot;&gt;&lt;script&gt;x&lt;/script&gt;");
    // The second element on the second page; the name is escaped in `NAME`, raw in `~NAME`.
    let item = &data.result["ITEMS"][0];
    assert_eq!(item["ID"], "100");

    // A huge page size is capped.
    params.insert("NEWS_COUNT".into(), json!(1_000_000_000));
    let request = PageRequest {
        path: "/news/",
        query: "",
        post: "",
    };
    let data = component(&db, &project, None, "news.list", &params, &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(data.result["NAV_RESULT"]["NavPageSize"], 500);

    // A name with markup: escaped in `NAME`.
    let data = run(&db, &project, "news.detail", "/news/a/", "").await;
    assert_eq!(data["NAME"], "Акция & скидки &lt;2026&gt;");
    assert_eq!(data["~NAME"], "Акция & скидки <2026>");
}

/// The built-in `bx:news.list` and `bx:news.detail` templates are rendered on a site
/// page in strict mode: no access to missing keys.
#[tokio::test(flavor = "multi_thread")]
async fn builtin_templates_render_on_page() {
    let site = TestSite::new().await;
    site.write(
        "pages/lenta.html",
        "---\ntitle: Feed\n---\n\
         {{ block(\"bx:news.list\", IBLOCK_ID=\"news\", NEWS_COUNT=2, PROPERTY_CODE=[\"SOURCE\"]) }}\
         {{ block(\"bx:news.detail\", IBLOCK_ID=\"news\", ELEMENT_CODE=\"itogi-goda\", PROPERTY_CODE=[\"SOURCE\"]) }}",
    );
    let state = site.state(Mode::Dev).await;
    let page = get(&state, "/lenta/").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("bx-news-detail"), "{}", page.body);
    assert!(page.body.contains("Year in review"), "{}", page.body);
    assert!(page.body.contains("Editorial team"), "{}", page.body);
}

/// A detail page not found: a message instead of
/// the template, status 404 only with a strict `SET_STATUS_404="Y"`, `SHOW_404` gives
/// the site's 404 page. The `MESSAGE_404` text is escaped.
#[tokio::test(flavor = "multi_thread")]
async fn missing_detail_shows_message_and_404_by_params() {
    let cases = [
        ("", StatusCode::OK, "Element not found"),
        (
            ", MESSAGE_404=\"  News item removed<br><script>alert(1)</script>  \"",
            StatusCode::OK,
            "News item removed<br />&lt;script&gt;alert(1)&lt;/script&gt;</span>",
        ),
        (
            ", SET_STATUS_404=\"Y\"",
            StatusCode::NOT_FOUND,
            "Element not found",
        ),
        (
            ", SET_STATUS_404=\"y\"",
            StatusCode::OK,
            "Element not found",
        ),
    ];
    for (args, status, want) in cases {
        let site = TestSite::new().await;
        site.write(
            "pages/kartochka.html",
            &format!(
                "---\ntitle: Card\n---\nORIGINAL\
                 {{{{ block(\"bx:news.detail\", IBLOCK_ID=\"news\", ELEMENT_CODE=\"net-takoy\"{args}) }}}}"
            ),
        );
        let state = site.state(Mode::Dev).await;
        let page = get(&state, "/kartochka/").await;
        assert_eq!(page.status, status, "{args}: {}", page.body);
        assert!(page.body.contains("ORIGINAL"), "{args}: {}", page.body);
        assert!(
            page.body
                .contains(&format!("<p><span class=\"errortext\">{want}")),
            "{args}: {}",
            page.body
        );
        assert!(!page.body.contains("<script>alert"), "{}", page.body);
    }

    let site = TestSite::new().await;
    site.write(
        "pages/kartochka.html",
        "---\ntitle: Card\n---\nORIGINAL\
         {{ block(\"bx:news.detail\", IBLOCK_ID=\"news\", ELEMENT_CODE=\"net-takoy\", SHOW_404=\"Y\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let page = get(&state, "/kartochka/").await;
    assert_eq!(page.status, StatusCode::NOT_FOUND, "{}", page.body);
    assert!(!page.body.contains("ORIGINAL"), "{}", page.body);
    assert!(!page.body.contains("errortext"), "{}", page.body);
}
