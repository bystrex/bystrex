#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bx:search.title`: a form with
//! suggestions; a suggestion request is a POST `ajax_call=y` to the same page, the response is
//! only the block's `ajax` template. Foreign input does not escape the markup, the page
//! does not accept other POSTs.

mod common;

use axum::http::StatusCode;
use bystrex_web::{AppState, Mode};
use common::{get, post_form, Reply, TestSite};
use serde_json::Value;

const DUMP: &str = "<script id=\"dump\" type=\"application/json\">\
    {{ {\"r\": arResult, \"p\": arParams}|tojson }}</script>";

/// The form's `q=…`: Cyrillic is encoded.
fn form(pairs: &str) -> String {
    pairs
        .split('&')
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            format!(
                "{k}={}",
                percent_encoding::utf8_percent_encode(v, percent_encoding::NON_ALPHANUMERIC)
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

async fn site() -> (TestSite, AppState) {
    let site = TestSite::new().await;
    let dir = "local/templates/main/components/bx/search.title/dump";
    put(&site, &format!("{dir}/template.html"), DUMP);
    put(&site, &format!("{dir}/ajax.html"), DUMP);
    let news = "CATEGORY_0_TITLE=\"News\", CATEGORY_0=[\"iblock_news\"], \
                CATEGORY_0_iblock_news=[\"all\"]";
    put(
        &site,
        "pages/hint.html",
        &format!(
            "---\ntitle: Hint\n---\n{{{{ block(\"bx:search.title\", template=\"dump\", \
             NUM_CATEGORIES=\"1\", TOP_COUNT=\"1\", {news}, SHOW_OTHERS=\"Y\", \
             CATEGORY_OTHERS_TITLE=\"Other <i>\", INPUT_ID=\"hint-input\", \
             PAGE=\"#SITE_DIR#search/\") }}}}"
        ),
    );
    put(
        &site,
        "pages/two.html",
        &format!(
            "---\ntitle: Two forms\n---\n{{{{ block(\"bx:search.title\", {news}) }}}}\n\
             {{{{ block(\"bx:search.title\", INPUT_ID=\"second\", CONTAINER_ID=\"c2\", \
             CATEGORY_0_TITLE=\"All\", CATEGORY_0=[\"main\", \"iblock_news\"]) }}}}"
        ),
    );
    let state = site.state(Mode::Dev).await;
    (site, state)
}

fn dump(reply: &Reply) -> (Value, Value) {
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let json = reply
        .body
        .split("<script id=\"dump\" type=\"application/json\">")
        .nth(1)
        .and_then(|s| s.split("</script>").next())
        .unwrap_or_else(|| panic!("{}", reply.body));
    let value: Value = serde_json::from_str(json).unwrap();
    (value["r"].clone(), value["p"].clone())
}

#[tokio::test(flavor = "multi_thread")]
async fn form_renders_with_one_script() {
    let (_site, state) = site().await;
    let reply = get(&state, "/two/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(body.contains("id=\"title-search-input\""), "{body}");
    assert!(body.contains("id=\"second\""), "{body}");
    assert!(body.contains("action=\"/search/index.php\""), "{body}");
    assert_eq!(body.matches("window.JCTitleSearch = function").count(), 1);
    assert_eq!(body.matches("new JCTitleSearch(").count(), 2);
    // Without a suggestion query: only the form.
    let (r, p) = dump(&get(&state, "/hint/").await);
    assert_eq!(
        r,
        serde_json::json!({"CATEGORIES": [], "FORM_ACTION": "/search/"})
    );
    assert_eq!(p["~CATEGORY_0"][0], "iblock_news");
    assert_eq!(p["CATEGORY_OTHERS_TITLE"], "Other &lt;i&gt;");
}

#[tokio::test(flavor = "multi_thread")]
async fn ajax_reply_is_only_the_fragment() {
    let (_site, state) = site().await;
    let reply = post_form(&state, "/two/", &form("ajax_call=y&INPUT_ID=second&q=off")).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(!body.contains("<html"), "{body}");
    assert!(!body.contains("JCTitleSearch"), "{body}");
    assert!(body.contains("<b>off</b>ice"), "{body}");
    assert!(body.contains("Все результаты"), "{body}");
    assert!(body.contains("href=\"/search/index.php?q=off\""), "{body}");
    // A foreign `INPUT_ID` gives the regular page; without it the first block answers.
    let reply = post_form(&state, "/two/", &form("ajax_call=y&INPUT_ID=nobody&q=off")).await;
    assert!(reply.body.contains("id=\"second\""), "{}", reply.body);
    let reply = post_form(&state, "/two/", &form("ajax_call=y&q=off")).await;
    assert!(!reply.body.contains("<html"), "{}", reply.body);
    assert!(reply.body.contains("<b>off</b>ice"), "{}", reply.body);
    // An empty query gives an empty response, as in the component.
    let reply = post_form(&state, "/two/", "ajax_call=y&q=+").await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body.trim(), "", "{}", reply.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn categories_overflow_others_and_layout() {
    let (_site, state) = site().await;
    // "ne" matches two words starting with "ne": one item in the category and "others".
    let (r, p) = dump(&post_form(&state, "/hint/", &form("ajax_call=y&q=ne&l=2")).await);
    assert_eq!(p["TOP_COUNT"], 1);
    assert_eq!(r["query"], "ne");
    assert_eq!(r["alt_query"], "");
    assert_eq!(r["phrase"], serde_json::json!({"NE": 0}));
    let items = r["CATEGORIES"]["0"]["ITEMS"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{r}");
    assert_eq!(items[0]["MODULE_ID"], "iblock");
    assert_eq!(items[0]["PARAM1"], "news");
    assert_eq!(items[1]["NAME"], "other");
    assert_eq!(items[1]["TYPE"], "all");
    assert_eq!(items[1]["URL"], "/search/?q=ne");
    assert_eq!(r["CATEGORIES"]["0"]["TITLE"], "News");
    assert_eq!(r["CATEGORIES_ITEMS_EXISTS"], true);
    // "site" matches only "Services": no news, there are "others".
    let (r, _) = dump(&post_form(&state, "/hint/", &form("ajax_call=y&q=site")).await);
    let cats = r["CATEGORIES"].as_object().unwrap();
    assert_eq!(cats.keys().collect::<Vec<_>>(), ["others", "all"], "{r}");
    assert_eq!(cats["others"]["TITLE"], "Other &lt;i&gt;");
    assert_eq!(cats["others"]["ITEMS"].as_array().unwrap().len(), 1);
    assert_eq!(cats["all"]["ITEMS"][0]["URL"], "/search/?q=site");
    // Nothing found: no categories.
    let (r, _) = dump(&post_form(&state, "/hint/", &form("ajax_call=y&q=qqq")).await);
    assert_eq!(r["CATEGORIES"], serde_json::json!([]));
    assert_eq!(r["CATEGORIES_ITEMS_EXISTS"], false);
    // Another layout: «jlt;lf» is searched as «одежда».
    let (r, _) = dump(&post_form(&state, "/hint/", &form("ajax_call=y&q=jlt;lf")).await);
    assert_eq!(r["alt_query"], "одежда");
    assert_eq!(r["query"], "jlt;lf");
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_requests_are_refused_or_inert() {
    let (_site, state) = site().await;
    let evil =
        form("ajax_call=y&q=<img src=x onerror=alert(1)> off&INPUT_ID=\"><svg onload=alert(2)>");
    let reply = post_form(&state, "/two/", &evil).await;
    assert_eq!(reply.status, StatusCode::OK);
    for bad in ["<img src=x", "<svg onload"] {
        assert!(!reply.body.contains(bad), "{bad}\n{}", reply.body);
    }
    // The suggestion query does not get into the page form.
    let reply = post_form(
        &state,
        "/two/",
        &form("ajax_call=y&INPUT_ID=x&q=<script>z</script>"),
    )
    .await;
    assert!(!reply.body.contains("<script>z"), "{}", reply.body);
    // The page does not accept other POSTs: without `ajax_call`, a large body.
    let reply = post_form(&state, "/two/", "q=1").await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
    let big = format!("ajax_call=y&q={}", "a".repeat(10_000));
    let reply = post_form(&state, "/two/", &big).await;
    assert_eq!(reply.status, StatusCode::METHOD_NOT_ALLOWED);
}
