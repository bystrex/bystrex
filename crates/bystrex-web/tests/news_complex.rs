#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The complex `bx:news`: a page with
//! the block is responsible for its SEF folder, the address selects the template page,
//! nested templates are looked up inside the complex component template.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const NEWS: &str = "---\ntitle: Press center\n---\n\
    {{ block(\"bx:news\", IBLOCK_ID=\"news\", SEF_MODE=\"Y\", SEF_FOLDER=\"/press/\", \
    SEF_URL_TEMPLATES={\"section\": \"#SECTION_CODE_PATH#/\", \
    \"detail\": \"#SECTION_CODE_PATH#/#ELEMENT_CODE#/\"}, template=TPL) }}";

fn page(site: &TestSite, name: &str, template: &str) {
    let text = NEWS
        .replace("/press/", &format!("/{name}/"))
        .replace("TPL", &format!("\"{template}\""));
    put(site, &format!("pages/{name}.html"), &text);
}

#[tokio::test(flavor = "multi_thread")]
async fn folder_routes_to_template_pages() {
    let site = TestSite::new().await;
    page(&site, "press", ".default");
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/press/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    for name in [
        "New office opening",
        "Year in review",
        "New standard adopted",
    ] {
        assert!(reply.body.contains(name), "{name}\n{}", reply.body);
    }

    let reply = get(&state, "/press/company/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Year in review"), "{}", reply.body);
    assert!(
        !reply.body.contains("New standard adopted"),
        "{}",
        reply.body
    );

    // Two candidates: there is no element `2026`, there is a section, so the section page.
    let reply = get(&state, "/press/company/2026/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("New office opening"), "{}", reply.body);
    assert!(!reply.body.contains("Year in review"), "{}", reply.body);

    let reply = get(&state, "/press/company/2026/new-office-opening/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply
            .body
            .contains("We have moved to a new office on the embankment."),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("href=\"/press/\""), "{}", reply.body);

    // Neither an element nor a section: 404, not a list.
    for path in ["/press/net/takoy/stranicy/", "/press/net/"] {
        let reply = get(&state, path).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}\n{}",
            reply.body
        );
    }
}

/// The part of the page between `start` and the next `end`.
fn between<'a>(body: &'a str, start: &str, end: &str) -> &'a str {
    let from = body.find(start).map_or("", |i| &body[i + start.len()..]);
    from.split(end).next().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn links_titles_and_chain_follow_folder() {
    let site = TestSite::new().await;
    page(&site, "press", ".default");
    let state = site.state(Mode::Dev).await;

    // List links follow the folder templates, not the infoblock masks.
    let reply = get(&state, "/press/").await;
    assert!(
        reply
            .body
            .contains("href=\"/press/industry/new-standard/\""),
        "{}",
        reply.body
    );
    assert!(
        !reply.body.contains("<h3><a href=\"/news/"),
        "{}",
        reply.body
    );
    assert_eq!(between(&reply.body, "<title>", "</title>"), "News");

    // A section list: the window title from the section SEO, the chain is the infoblock linking to the folder.
    let reply = get(&state, "/press/company/").await;
    let body = &reply.body;
    assert_eq!(
        between(body, "<title>", "</title>"),
        "Company news — Example"
    );
    let chain = between(body, "aria-label=\"Breadcrumbs\">", "</nav>");
    let iblock = chain.find("href=\"/press/\">News</a>").expect(chain);
    let section = chain.find("href=\"/press/company/\">").expect(chain);
    assert!(iblock < section, "{chain}");
    assert!(!chain.contains("Press center"), "{chain}");

    // A detail page: the window title and description are the element SEO, sections in the chain,
    // its own canonical.
    let path = "/press/company/2026/new-office-opening/";
    let reply = get(&state, path).await;
    let body = &reply.body;
    assert_eq!(
        between(body, "<title>", "</title>"),
        "New office opening — company news"
    );
    assert!(
        body.contains("<meta name=\"description\" content=\"We have moved to a new office.\">"),
        "{body}"
    );
    assert!(
        body.contains(&format!(
            "rel=\"canonical\" href=\"http://localhost:8080{path}\""
        )),
        "{body}"
    );
    let chain = between(body, "aria-label=\"Breadcrumbs\">", "</nav>");
    for link in ["/press/", "/press/company/", "/press/company/2026/"] {
        assert!(
            chain.contains(&format!("href=\"{link}\"")),
            "{link}\n{chain}"
        );
    }
    // The news is an Article for search engines, with its absolute address.
    assert!(body.contains("\"@type\":\"Article\""), "{body}");
    assert!(
        body.contains(&format!("\"url\":\"http://localhost:8080{path}\"")),
        "{body}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn own_pages_and_nested_templates() {
    let site = TestSite::new().await;
    page(&site, "press", "press");
    let folder = "local/templates/main/components/bx/news/press";
    put(
        &site,
        &format!("{folder}/detail.html"),
        "<div id=\"own-detail\">{{ block(\"bx:news.detail\", IBLOCK_ID=arParams.IBLOCK_ID, \
         ELEMENT_CODE=arResult.VARIABLES.ELEMENT_CODE, SECTION_CODE=arResult.VARIABLES.SECTION_CODE, \
         DETAIL_URL=arResult.FOLDER ~ arResult.URL_TEMPLATES.detail) }}</div>",
    );
    put(
        &site,
        &format!("{folder}/bx/news.detail/.default/template.html"),
        "<h2 id=\"nested\">{{ arResult.NAME|safe }}</h2>",
    );
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/press/company/2026/new-office-opening/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply
            .body
            .contains("<div id=\"own-detail\"><h2 id=\"nested\">New office opening</h2></div>"),
        "{}",
        reply.body
    );
    // There is no own list page: the built-in one, with the shared `news.list` template.
    let reply = get(&state, "/press/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("Year in review"), "{}", reply.body);
    assert!(!reply.body.contains("own-detail"), "{}", reply.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_addresses_and_folders() {
    let site = TestSite::new().await;
    page(&site, "press", ".default");
    // A folder with `..` is not SEF: the page is responsible only for its own address.
    put(
        &site,
        "pages/bad.html",
        &NEWS
            .replace("/press/", "/bad/../press/")
            .replace("TPL", "\".default\""),
    );
    let state = site.state(Mode::Dev).await;
    for path in [
        "/press/%3Cscript%3Ealert(1)%3C/script%3E/",
        "/press/a%22b/x/",
        "/press/%2e%2e/%2e%2e/",
        "/press/company//2026/",
    ] {
        let reply = get(&state, path).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}\n{}",
            reply.body
        );
        assert!(!reply.body.contains("<script>alert(1)"), "{path}");
    }
    let reply = get(&state, "/bad/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(
        get(&state, "/bad/company/").await.status,
        StatusCode::NOT_FOUND
    );
    // The `/press/` folder is served only by its page.
    let reply = get(&state, "/press/company/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_names_stay_text_in_title_and_chain() {
    let site = TestSite::new().await;
    page(&site, "press", ".default");
    let records = serde_json::json!({
        "manifest": {"format": 1, "source": "synthetic", "counts": {"section": 1, "element": 1}},
        "records": [
            {"kind": "section", "iblock": "news", "id": 13, "xml_id": "s-x", "code": "zlo",
             "name": "<img src=x onerror=alert(1)>",
             "seo": {"keywords": "evil, \"><i>section"}},
            {"kind": "element", "iblock": "news", "id": 120, "xml_id": "e-x", "section_xml_id": "s-x",
             "code": "vzlom", "name": "</title><script>alert(2)</script>",
             "active_from": "2026-01-01T00:00:00",
             "seo": {"keywords": "hack, </title><b>"}}
        ]
    });
    let file = site.root().join("hostile.json");
    std::fs::write(&file, records.to_string()).unwrap();
    let outcome = bystrex_db::project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    let state = site.state(Mode::Dev).await;

    for path in ["/press/zlo/", "/press/zlo/vzlom/"] {
        let reply = get(&state, path).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}\n{}", reply.body);
        let body = &reply.body;
        assert!(!body.contains("<script>alert(2)"), "{path}\n{body}");
        assert!(!body.contains("<img src=x"), "{path}\n{body}");
        assert_eq!(body.matches("</title>").count(), 1, "{path}\n{body}");
    }
    let reply = get(&state, "/press/zlo/vzlom/").await;
    assert!(
        between(&reply.body, "<title>", "</title>")
            .contains("&lt;/title&gt;&lt;script&gt;alert(2)&lt;/script&gt;"),
        "{}",
        reply.body
    );
    // META KEYWORDS from the export, through `SET_META_KEYWORDS`, as text.
    assert!(
        reply
            .body
            .contains("<meta name=\"keywords\" content=\"hack, &lt;/title&gt;&lt;b&gt;\">"),
        "{}",
        reply.body
    );
    let reply = get(&state, "/press/zlo/").await;
    assert!(
        reply
            .body
            .contains("<meta name=\"keywords\" content=\"evil, &quot;&gt;&lt;i&gt;section\">"),
        "{}",
        reply.body
    );
}
