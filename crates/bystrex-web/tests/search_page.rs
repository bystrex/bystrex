#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bx:search.page`: `arResult` shaped like
//! the search component on top of the Bystrex index: query, tags, areas, dates,
//! addresses; foreign input does not escape the markup and does not drag service
//! parameters into links.

mod common;

use axum::http::StatusCode;
use bystrex_web::{AppState, Mode};
use common::{get, TestSite};
use serde_json::Value;

const DUMP: &str = "<script id=\"dump\" type=\"application/json\">\
    {{ {\"r\": arResult, \"p\": arParams}|tojson }}</script>";

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

async fn site() -> (TestSite, AppState) {
    let site = TestSite::new().await;
    put(
        &site,
        "local/templates/main/components/bx/search.page/dump/template.html",
        DUMP,
    );
    let call = |template: &str| {
        format!(
            "{{{{ block(\"bx:search.page\", template=\"{template}\", \
             arrFILTER=[\"iblock_news\"], arrFILTER_iblock_news=[\"all\"], \
             arrWHERE=[\"iblock_news\", \"forum\"], SHOW_WHEN=\"Y\", TAGS_INHERIT=\"Y\", \
             PAGE_RESULT_COUNT=\"2\", USE_LANGUAGE_GUESS=\"Y\") }}}}"
        )
    };
    put(
        &site,
        "pages/find.html",
        &format!("---\ntitle: Search\n---\n{}", call("dump")),
    );
    put(
        &site,
        "pages/look.html",
        &format!("---\ntitle: Search\n---\n{}", call("")),
    );
    put(
        &site,
        "pages/everywhere.html",
        "---\ntitle: Everywhere\n---\n{{ block(\"bx:search.page\", template=\"dump\") }}",
    );
    let state = site.state(Mode::Dev).await;
    (site, state)
}

async fn dump(state: &AppState, url: &str) -> (Value, Value) {
    let reply = get(state, url).await;
    assert_eq!(reply.status, StatusCode::OK, "{url}\n{}", reply.body);
    let json = reply
        .body
        .split("<script id=\"dump\" type=\"application/json\">")
        .nth(1)
        .and_then(|s| s.split("</script>").next())
        .unwrap_or_else(|| panic!("{url}\n{}", reply.body));
    let value: Value = serde_json::from_str(json).unwrap();
    (value["r"].clone(), value["p"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn result_has_component_shape() {
    let (_site, state) = site().await;
    let (r, p) = dump(&state, "/find/?q=office&tags=company&utm=a%20b").await;
    let req = &r["REQUEST"];
    assert_eq!(req["QUERY"], "office");
    assert_eq!(req["~TAGS"], "company");
    assert_eq!(req["TAGS_ARRAY"]["company"], "company");
    assert_eq!(req["HOW"], "");
    assert!(req.get("ORIGINAL_QUERY").is_none(), "{req}");
    assert_eq!(r["URL"], "/find/?q=office&amp;where=&amp;tags=company");
    assert!(r.get("ORIGINAL_QUERY_URL").is_none());
    assert_eq!(r["DROPDOWN"], serde_json::json!({"iblock_news": "News"}));
    assert_eq!(
        r["FOLDER_PATH"],
        "/local/templates/main/components/bx/search.page/dump"
    );
    assert_eq!(r["ERROR_CODE"], 0, "{r}");
    let items = r["SEARCH"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{r}");
    let item = &items[0];
    assert_eq!(item["MODULE_ID"], "iblock");
    assert_eq!(item["ITEM_ID"], "102");
    assert_eq!(item["PARAM1"], "news");
    assert_eq!(item["TITLE"], "New office opening");
    assert_eq!(item["TITLE_FORMATED_TYPE"], "html");
    assert!(
        item["TITLE_FORMATED"].as_str().unwrap().contains("<b>"),
        "{item}"
    );
    assert!(
        item["BODY_FORMATED"]
            .as_str()
            .unwrap()
            .contains("<b>office</b>"),
        "{item}"
    );
    assert!(
        item["~URL"]
            .as_str()
            .unwrap()
            .ends_with("/otkrytie-novogo-ofisa/"),
        "{item}"
    );
    assert_eq!(item["DATE_CHANGE"], "14.03.2026");
    assert_eq!(item["FULL_DATE_CHANGE"], "14.03.2026 10:00:00");
    assert_eq!(item["~TAGS"], "office, company");
    // A tag link adds it to the selected ones; other parameters come after.
    let tags = item["TAGS"].as_array().unwrap();
    assert_eq!(tags[0]["TAG_NAME"], "office");
    assert_eq!(
        tags[0]["URL"],
        "/find/?tags=company%2Coffice\
         &q=office&utm=a+b"
    );
    let chain = &r["TAGS_CHAIN"][0];
    assert_eq!(chain["TAG_NAME"], "company");
    assert_eq!(chain["TAG_WITHOUT"], "/find/?tags=&q=office&utm=a+b");
    assert_eq!(r["NAV_RESULT"]["NavRecordCount"], 1);
    assert_eq!(p["PAGE_RESULT_COUNT"], 2);
    assert_eq!(p["~arrFILTER"][0], "iblock_news");
    assert_eq!(p["SHOW_WHEN"], true);
    assert_eq!(p["PAGER_TITLE"], "Search results");

    // Without a query and tags: the empty query error, as in the component.
    let (r, _) = dump(&state, "/find/").await;
    assert_eq!(r["REQUEST"]["QUERY"], false);
    assert_eq!(r["REQUEST"]["TAGS"], false);
    assert_eq!(r["ERROR_CODE"], 3);
    assert!(r.get("NAV_STRING").is_none());
    // Tags only: search without words.
    let (r, _) = dump(&state, "/find/?tags=office").await;
    assert_eq!(r["SEARCH"].as_array().unwrap().len(), 1, "{r}");
    // Another layout: «jlt;lf» is «одежда».
    let (r, _) = dump(&state, "/find/?q=jlt%3Blf").await;
    assert_eq!(r["REQUEST"]["~ORIGINAL_QUERY"], "jlt;lf", "{r}");
    assert_eq!(r["REQUEST"]["~QUERY"], "одежда");
    assert_eq!(
        r["ORIGINAL_QUERY_URL"],
        "/find/?q=jlt%3Blf&amp;spell=1&amp;where="
    );
    let (r, _) = dump(&state, "/find/?q=jlt%3Blf&spell=1").await;
    assert_eq!(r["REQUEST"]["~QUERY"], "jlt;lf");
}

#[tokio::test(flavor = "multi_thread")]
async fn scope_dates_and_paging() {
    let (_site, state) = site().await;
    // «Услуги» is outside arrFILTER; without the restriction they are found.
    let (r, _) = dump(&state, "/find/?q=site").await;
    assert_eq!(r["SEARCH"], serde_json::json!([]), "{r}");
    let (r, _) = dump(&state, "/everywhere/?q=site").await;
    assert!(!r["SEARCH"].as_array().unwrap().is_empty(), "{r}");
    // The `where` area: pages outside the selected filter give empty.
    let (r, _) = dump(&state, "/find/?q=office&where=main").await;
    assert_eq!(r["SEARCH"], serde_json::json!([]), "{r}");
    let (r, _) = dump(&state, "/find/?q=office&where=iblock_news").await;
    assert_eq!(r["SEARCH"].as_array().unwrap().len(), 1, "{r}");
    // Dates: 102 changed on 14.03.2026.
    let (r, _) = dump(&state, "/find/?q=office&from=15.03.2026").await;
    assert_eq!(r["REQUEST"]["FROM"], "15.03.2026");
    assert_eq!(r["SEARCH"], serde_json::json!([]), "{r}");
    let (r, _) = dump(&state, "/find/?q=office&from=31.02.2026").await;
    assert_eq!(r["REQUEST"]["FROM"], "");
    assert_eq!(r["SEARCH"].as_array().unwrap().len(), 1, "{r}");
    // Paged by 2; a number past the end gives the last page.
    let (r, _) = dump(&state, "/find/?q=new OR review OR office&how=d&PAGEN_1=9").await;
    assert_eq!(r["NAV_RESULT"]["NavRecordCount"], 3, "{r}");
    assert_eq!(r["NAV_RESULT"]["NavPageNomer"], 2, "{r}");
    assert_eq!(r["SEARCH"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["REQUEST"]["HOW"], "d");
}

#[tokio::test(flavor = "multi_thread")]
async fn builtin_template_renders_results() {
    let (_site, state) = site().await;
    let reply = get(&state, "/look/?q=office").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("class=\"bx-search-page\""),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains("otkrytie-novogo-ofisa/"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("<b>office</b>"), "{}", reply.body);
    let reply = get(&state, "/look/").await;
    assert!(!reply.body.contains("bx-search-error"), "{}", reply.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_input_stays_text() {
    let (site, state) = site().await;
    site.filter_off().await;
    state.reload_filter().await;
    let evil = "/look/?q=%3Cscript%3Ealert(1)%3C%2Fscript%3E\
        &tags=%22%3E%3Cimg%20src%3Dx%20onerror%3Dalert(2)%3E,office\
        &where=%22%3E%3Csvg%20onload%3Dalert(3)%3E&sessid=SECRET1&PHPSESSID=SECRET2\
        &%22%3E%3Cb%3E=%3Ci%3E";
    let reply = get(&state, evil).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    for bad in [
        "<script>alert(1)",
        "<img src=x",
        "<svg onload",
        "<i>",
        "SECRET1",
        "SECRET2",
    ] {
        assert!(!body.contains(bad), "{bad}\n{body}");
    }
    let (r, _) = dump(&state, &evil.replace("/look/", "/find/")).await;
    let text = r.to_string();
    for bad in ["SECRET1", "SECRET2"] {
        assert!(!text.contains(bad), "{bad}\n{text}");
    }
    assert_eq!(
        r["REQUEST"]["QUERY"],
        "&lt;script&gt;alert(1)&lt;/script&gt;"
    );
    assert_eq!(
        r["TAGS_CHAIN"][0]["TAG_NAME"],
        "&quot;&gt;&lt;img src=x onerror=alert(2)&gt;"
    );
    assert_eq!(
        r["REQUEST"]["WHERE"],
        "&quot;&gt;&lt;svg onload=alert(3)&gt;"
    );
    // Hundreds of tags do not multiply links: the first 20 count.
    let many: Vec<String> = (0..300).map(|i| format!("t{i}")).collect();
    let (r, _) = dump(&state, &format!("/find/?tags={}", many.join(","))).await;
    assert_eq!(r["TAGS_CHAIN"].as_array().unwrap().len(), 20);
}
