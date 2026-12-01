#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Facet counters match the expected ones on the fixture,
//! the legacy filter address serves the same selection.

mod common;

use std::collections::BTreeMap;

use axum::http::StatusCode;
use bystrex_web::{AppState, Mode};
use common::{get, get_with, repo, TestSite};
use serde_json::Value;

/// Page data the test theme outputs in `<script id="dump">`.
async fn dump(state: &AppState, url: &str) -> Value {
    let reply = get(state, url).await;
    assert_eq!(reply.status, StatusCode::OK, "{url}: {}", reply.body);
    let start = reply
        .body
        .find("<script id=\"dump\" type=\"application/json\">")
        .unwrap();
    let rest = &reply.body[start..];
    let json = &rest[rest.find('>').unwrap() + 1..rest.find("</script>").unwrap()];
    serde_json::from_str(json).unwrap()
}

fn facet<'a>(page: &'a Value, code: &str) -> &'a Value {
    page["filter"]["facets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == code)
        .unwrap_or_else(|| panic!("no facet {code}"))
}

fn counts(page: &Value, code: &str) -> BTreeMap<String, u64> {
    facet(page, code)["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["key"].as_str().unwrap().to_owned(),
                v["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn facet_counts_match_reference() {
    let site = TestSite::with_vacancies().await;
    let state = site.state(Mode::Serve).await;
    let text = std::fs::read_to_string(repo().join("fixtures/filter.expected.json")).unwrap();
    let expected: Value = serde_json::from_str(&text).unwrap();

    for case in expected["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let mut urls = vec![case["url"].as_str().unwrap()];
        urls.extend(
            case["same_as"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|u| u.as_str().unwrap()),
        );
        for url in urls {
            let page = dump(&state, url).await;
            assert_eq!(page["items"], case["items"], "{id} {url}: selection");
            let canonical = format!(
                "http://localhost:8080{}",
                case["canonical"].as_str().unwrap()
            );
            assert_eq!(
                page["seo"]["canonical"],
                canonical.as_str(),
                "{id} {url}: canonical"
            );
            for (code, want) in case["counts"].as_object().unwrap() {
                let want: BTreeMap<String, u64> = serde_json::from_value(want.clone()).unwrap();
                let got = counts(&page, code);
                for (key, n) in &want {
                    assert_eq!(got.get(key), Some(n), "{id} {url}: {code}={key}");
                }
                assert_eq!(got.len(), want.len(), "{id} {url}: values {code}: {got:?}");
            }
            for (code, bounds) in case["range"].as_object().unwrap() {
                let f = facet(&page, code);
                assert_eq!(
                    [&f["min"], &f["max"]],
                    [&bounds[0], &bounds[1]],
                    "{id} {url}: {code}"
                );
            }
        }
    }
    for url in expected["not_found"].as_array().unwrap() {
        let reply = get(&state, url.as_str().unwrap()).await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{url}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn canonical_form_and_query_redirects() {
    let site = TestSite::with_vacancies().await;
    let state = site.state(Mode::Serve).await;

    let reply = get(&state, "/vacancies/f/city-moskva,kazan/").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        reply.location.as_deref(),
        Some("/vacancies/f/city-kazan,moskva/")
    );

    let reply = get(
        &state,
        "/vacancies/?f.city=moskva&f.employment=polnaya&f.salary.from=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(
        reply.location.as_deref(),
        Some("/vacancies/f/city-moskva/employment-polnaya/")
    );

    // A value's link toggles it in the selection.
    let page = dump(&state, "/vacancies/f/city-moskva/").await;
    let kazan = facet(&page, "CITY")["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == "kazan")
        .unwrap()
        .clone();
    assert_eq!(kazan["url"], "/vacancies/f/city-kazan,moskva/");
    assert_eq!(page["filter"]["clear_url"], "/vacancies/");
    assert_eq!(page["seo"]["robots"], "noindex, follow");
    assert_eq!(page["seo"]["h1"], "Вакансии: Москва");
}

#[tokio::test(flavor = "multi_thread")]
async fn htmx_gets_results_fragment() {
    let site = TestSite::with_vacancies().await;
    let state = site.state(Mode::Serve).await;
    let reply = get_with(
        &state,
        "/vacancies/?f.city=kazan",
        &[("hx-request", "true")],
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        reply.body,
        "<ul id=\"items\"><li>call-center</li><li>devops</li></ul>"
    );
    assert_eq!(reply.push_url.as_deref(), Some("/vacancies/f/city-kazan/"));
}

#[tokio::test(flavor = "multi_thread")]
async fn landing_overrides_seo() {
    let site = TestSite::with_vacancies().await;
    site.write(
        "schema/vacancies.toml",
        "[[landing]]\nurl = \"/vacancies/f/city-moskva/\"\ntitle = \"Работа в Москве\"\n\
         h1 = \"Вакансии в Москве\"\ndescription = \"Свежие вакансии в Москве.\"\n\
         text = \"<p>Работа в столице.</p>\"\n",
    );
    let state = site.state(Mode::Serve).await;
    let page = dump(&state, "/vacancies/f/city-moskva/").await;
    assert_eq!(page["seo"]["title"], "Работа в Москве");
    assert_eq!(page["seo"]["h1"], "Вакансии в Москве");
    assert_eq!(page["seo"]["robots"], "index, follow");
    assert_eq!(
        page["filter"]["landing"]["text"],
        "<p>Работа в столице.</p>"
    );
    // The same set via the legacy address: a landing page, canonical is the new address.
    let page = dump(&state, "/vacancies/filter/city-is-москва/apply/").await;
    assert_eq!(page["seo"]["title"], "Работа в Москве");
    assert_eq!(
        page["seo"]["canonical"],
        "http://localhost:8080/vacancies/f/city-moskva/"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn site_search_uses_morphology() {
    let site = TestSite::with_vacancies().await;
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/search/?q=%D1%80%D0%B0%D0%B7%D1%80%D0%B0%D0%B1%D0%BE%D1%82%D1%87%D0%B8%D0%BA%D0%B8+%D0%BC%D0%BE%D1%81%D0%BA%D0%B2%D0%B0").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    // «разработчики москва» → «Rust-разработчик», city Moscow; the St. Petersburg one does not match.
    assert!(
        reply.body.contains("/vacancies/it/rust-developer/"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("/vacancies/it/frontend-developer/"));
    assert!(reply.body.contains("noindex, follow"));
    // An inactive vacancy does not get into search.
    let reply = get(
        &state,
        "/search/?q=%D0%B0%D1%80%D1%85%D0%B8%D0%B2%D0%BD%D0%B0%D1%8F",
    )
    .await;
    assert!(!reply.body.contains("/vacancies/it/archive/"));

    // Typed in the English layout: «hfphf,jnxbr» → «разработчик», a "search as typed" link.
    let reply = get(&state, "/search/?q=hfphf%2Cjnxbr").await;
    assert!(
        reply.body.contains("/vacancies/it/rust-developer/"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("spell=1"), "{}", reply.body);
    let reply = get(&state, "/search/?q=hfphf%2Cjnxbr&spell=1").await;
    assert!(!reply.body.contains("/vacancies/it/rust-developer/"));
    // A query error is shown instead of the results.
    let reply = get(&state, "/search/?q=%28rust").await;
    assert!(
        reply.body.contains("Unbalanced parenthesis"),
        "{}",
        reply.body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrix_filter_urls_stay_canonical() {
    let site = TestSite::with_vacancies().await;
    site.write(
        "schema/vacancies.toml",
        "[iblock]\ncode = \"vacancies\"\nname = \"Вакансии\"\n\
         url_list = \"#SITE_DIR#/vacancies/\"\n\
         url_section = \"#SITE_DIR#/vacancies/#SECTION_CODE#/\"\n\
         url_element = \"#SITE_DIR#/vacancies/#SECTION_CODE#/#ELEMENT_CODE#/\"\n\
         filter_urls = \"bitrix\"\n",
    );
    let state = site.state(Mode::Serve).await;
    let decode = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8_lossy()
            .into_owned()
    };

    // The legacy address is canonical: the same selection, canonical points to it in Bitrix order.
    let page = dump(
        &state,
        "/vacancies/filter/city-is-москва-or-казань/employment-is-full/apply/",
    )
    .await;
    assert_eq!(
        page["seo"]["canonical"],
        "http://localhost:8080/vacancies/filter/city-is-казань-or-москва/employment-is-full/apply/"
    );
    let kazan = facet(&page, "CITY")["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == "kazan")
        .unwrap()
        .clone();
    assert_eq!(
        kazan["url"],
        "/vacancies/filter/city-is-москва/employment-is-full/apply/"
    );

    // The short address and the form lead to the Bitrix address.
    let reply = get(&state, "/vacancies/f/city-moskva/salary-90000../").await;
    assert_eq!(reply.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        decode(reply.location.as_deref().unwrap()),
        "/vacancies/filter/city-is-москва/salary-from-90000/apply/"
    );
    let reply = get(&state, "/vacancies/?f.employment=polnaya").await;
    assert_eq!(
        decode(reply.location.as_deref().unwrap()),
        "/vacancies/filter/employment-is-full/apply/"
    );
}
