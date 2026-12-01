#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bx:main.include` against the `fixtures/compat/template-data.json` cases
//! (`main.include`): the page and parameters find the same area file
//! (`arResult.FILE`), and without a file nothing is output.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, repo, TestSite};
use serde_json::Value;

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn cases() -> Vec<Value> {
    let path = repo().join("fixtures/compat/template-data.json");
    let all: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    all["components"]["main.include"]["cases"]
        .as_array()
        .unwrap()
        .clone()
}

/// A previous site file → an area: `/about/index_inc.php` → `areas/about/index_inc.html`.
fn area(file: &str) -> String {
    format!(
        "areas/{}.html",
        file.trim_start_matches('/').trim_end_matches(".php")
    )
}

/// A previous site page → a page and address: `/about/index.php` → `/about/`.
fn page(page: &str) -> (String, String) {
    let dir = page.trim_end_matches("index.php");
    (format!("pages{dir}index.html"), dir.to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn areas_match_reference_cases() {
    let cases = cases();
    assert_eq!(cases.len(), 4);
    for (i, case) in cases.iter().enumerate() {
        let site = TestSite::new().await;
        let file = case["result"]["FILE"].as_str();
        if let Some(file) = file {
            put(&site, &area(file), &format!("<i id=\"area\">{file}</i>"));
        }
        let (rel, url) = page(case["page"].as_str().unwrap_or("/ref/index.php"));
        let args: Vec<String> = case["params"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        put(
            &site,
            &rel,
            &format!(
                "---\ntitle: Case\n---\n[{{{{ block(\"bx:main.include\", {}) }}}}]",
                args.join(", ")
            ),
        );
        let state = site.state(Mode::Dev).await;
        let reply = get(&state, &url).await;
        assert_eq!(reply.status, StatusCode::OK, "case {i}: {}", reply.body);
        match file {
            Some(file) => assert!(
                reply.body.contains(&format!("[<i id=\"area\">{file}</i>]")),
                "case {i}: {}",
                reply.body
            ),
            None => {
                assert_eq!(case["output"], "");
                assert!(reply.body.contains("[]"), "case {i}: {}", reply.body);
            }
        }
    }
}
