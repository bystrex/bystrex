#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `search.page` and `search.title` data against the
//! `fixtures/compat/template-data.json` cases on top of the index of the
//! `fixtures/template-site.json` set.

mod reference;

use bystrex_web::compat::{component, PageRequest};
use reference::{diff, fixture, given, site};
use serde_json::json;

/// Search over the set's index (`search.page`); the block sets the template folder.
#[tokio::test(flavor = "multi_thread")]
async fn search_page_matches_reference() {
    let (dir, db, project) = site().await;
    let index = bystrex_web::indexer::open(dir.path(), &project, &db, None)
        .await
        .unwrap();
    let request = PageRequest {
        path: "/search/",
        query: "q=%D1%81%D0%BA%D0%B8%D0%B4%D0%BA%D0%B8&tags=%D0%B0%D0%BA%D1%86%D0%B8%D0%B8",
        post: "",
    };
    let name = "search.page";
    let data = component(&db, &project, Some(&index), name, &given(name), &request)
        .await
        .unwrap()
        .unwrap();
    let mut got = data.result;
    got["FOLDER_PATH"] = json!("/local/templates/main/components/bx/search.page/.default");
    let want = &fixture()["components"][name]["result"];
    let mut out = Vec::new();
    diff("", want, &got, &mut out);
    assert!(
        out.is_empty(),
        "search.page mismatches:\n{}\n{got:#}",
        out.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn search_title_matches_reference() {
    let (dir, db, project) = site().await;
    let index = bystrex_web::indexer::open(dir.path(), &project, &db, None)
        .await
        .unwrap();
    // POST ajax_call=y&INPUT_ID=title-search-input&q=ски&l=2
    let request = PageRequest {
        path: "/",
        query: "",
        post: "ajax_call=y&INPUT_ID=title-search-input&q=%D1%81%D0%BA%D0%B8&l=2",
    };
    let name = "search.title";
    let data = component(&db, &project, Some(&index), name, &given(name), &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(data.page.as_deref(), Some("ajax"));
    let want = &fixture()["components"][name]["result"];
    let mut out = Vec::new();
    diff("", want, &data.result, &mut out);
    assert!(
        out.is_empty(),
        "search.title mismatches:\n{}\n{:#}",
        out.join("\n"),
        data.result
    );
    // Without a suggestion query: only the form.
    let request = PageRequest {
        path: "/",
        query: "",
        post: "",
    };
    let data = component(&db, &project, Some(&index), name, &given(name), &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(data.page, None);
    assert_eq!(
        data.result,
        json!({ "CATEGORIES": [], "FORM_ACTION": "/search/index.php" })
    );
}
