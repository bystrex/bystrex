#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex check` catches a broken template; the server does not crash on it.

mod common;

use axum::http::StatusCode;
use bystrex_web::{check, Mode};
use common::{get, TestSite};

const ELEMENT_URL: &str = "/news/company/2026/new-office-opening/";

#[tokio::test(flavor = "multi_thread")]
async fn clean_project_passes() {
    let site = TestSite::new().await;
    let report = check(site.root()).await;
    assert!(report.ok, "{:#?}", report.diagnostics);
    assert_eq!(report.errors, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn builtin_search_page_passes_check() {
    // ORIGINAL_QUERY exists only after a keyboard layout fix; the built-in template
    // must not fail the strict trial render without it.
    let site = TestSite::new().await;
    site.write(
        "pages/search.html",
        "---\ntitle: Search\n---\n{{ block(\"bx:search.page\", PAGE_RESULT_COUNT=\"10\") }}\n",
    );
    let report = check(site.root()).await;
    assert!(report.ok, "{:#?}", report.diagnostics);
}

#[tokio::test(flavor = "multi_thread")]
async fn syntax_error_is_reported_with_file_and_line() {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/news.element.html",
        "{% extends \"layout.html\" %}\n{% block content %}\n<h1>{{ element.name </h1>\n{% endblock %}\n",
    );
    let report = check(site.root()).await;
    assert!(!report.ok);
    let found = report
        .diagnostics
        .iter()
        .find(|d| d.code == "BX501")
        .unwrap_or_else(|| panic!("no BX501: {:#?}", report.diagnostics));
    assert_eq!(found.file, "local/templates/main/news.element.html");
    assert_eq!(found.line, Some(3));
    // Machine-readable output for an AI agent.
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["ok"], false);
    assert!(json["diagnostics"][0]["code"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_variable_and_missing_template_are_reported() {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/news.element.html",
        "{% extends \"layout.html\" %}\n{% block content %}\n{{ element.props.NO_SUCH_PROPERTY }}\n{{ elemnt.name }}\n{% endblock %}\n",
    );
    std::fs::remove_file(site.root().join("local/templates/main/services.html")).unwrap();
    let report = check(site.root()).await;
    let codes: Vec<&str> = report.diagnostics.iter().map(|d| d.code).collect();
    assert!(codes.contains(&"BX503"), "{:#?}", report.diagnostics);
    assert!(codes.contains(&"BX502"), "{:#?}", report.diagnostics);
    let trial = report
        .diagnostics
        .iter()
        .find(|d| d.code == "BX503")
        .unwrap();
    assert_eq!(trial.file, "local/templates/main/news.element.html");
}

#[tokio::test(flavor = "multi_thread")]
async fn static_analysis_finds_errors_in_branches_not_rendered() {
    let site = TestSite::new().await;
    // The branch is not run on sample data: the trial render does not see it.
    site.write(
        "local/templates/main/news.element.html",
        "{% extends \"layout.html\" %}\n{% block content %}\n{% if false %}\n\
         {{ element.props.SORCE }}{{ elemnt.name }}\n{% endif %}\n\
         {# element.props.OLD in a comment does not count #}\n{% endblock %}\n",
    );
    site.write(
        "local/templates/main/components/bx/iblock.list/.default/template.html",
        "{% for e in elements %}{% if false %}{{ e.props.DURATON }}{{ e.props.TAGS }}{% endif %}{% endfor %}",
    );
    let report = check(site.root()).await;
    let found = |code: &str, file: &str| {
        report
            .diagnostics
            .iter()
            .filter(|d| d.code == code && d.file == file)
            .collect::<Vec<_>>()
    };
    let element = found("BX504", "local/templates/main/news.element.html");
    assert_eq!(element.len(), 1, "{:#?}", report.diagnostics);
    assert_eq!(element[0].line, Some(4));
    assert!(
        element[0].message.contains("SORCE"),
        "{}",
        element[0].message
    );
    assert!(
        element[0]
            .hint
            .as_deref()
            .unwrap_or_default()
            .contains("SOURCE"),
        "{:?}",
        element[0].hint
    );
    // The block is not bound to an infoblock: the property is checked across all site infoblocks.
    let block = found(
        "BX504",
        "local/templates/main/components/bx/iblock.list/.default/template.html",
    );
    assert_eq!(block.len(), 1, "{:#?}", report.diagnostics);
    assert!(block[0]
        .hint
        .as_deref()
        .unwrap_or_default()
        .contains("DURATION"));
    let var = found("BX506", "local/templates/main/news.element.html");
    assert_eq!(var.len(), 1, "{:#?}", report.diagnostics);
    assert!(var[0].message.contains("elemnt"));
    assert_eq!(var[0].line, Some(4));
    assert!(!report.ok);
}

#[tokio::test(flavor = "multi_thread")]
async fn broken_template_does_not_crash_server_and_recovers() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Dev).await;
    assert_eq!(get(&state, ELEMENT_URL).await.status, StatusCode::OK);

    let good = std::fs::read_to_string(site.root().join("local/templates/main/news.element.html"))
        .unwrap();
    site.write(
        "local/templates/main/news.element.html",
        "{% block content %}{{ element.name ",
    );
    site.write("local/templates/main/marker.html", "");

    let reply = get(&state, ELEMENT_URL).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    // The dev page names the file with the error.
    assert!(
        reply
            .body
            .contains("local/templates/main/news.element.html"),
        "{}",
        reply.body
    );
    // The other pages work.
    assert_eq!(get(&state, "/news/").await.status, StatusCode::OK);
    assert_eq!(get(&state, "/healthz").await.status, StatusCode::OK);

    // After the fix the file is picked up without a restart.
    site.write("local/templates/main/news.element.html", &good);
    std::fs::remove_file(site.root().join("local/templates/main/marker.html")).unwrap();
    assert_eq!(get(&state, ELEMENT_URL).await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn production_hides_template_error_details() {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/news.element.html",
        "{% extends \"layout.html\" %}{% block content %}{{ block(\"no.such.block\") }}{% endblock %}",
    );
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, ELEMENT_URL).await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!reply.body.contains("no.such.block"));
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_are_checked() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/a.js",
        "\nbystrex.on(\"before:element.sav\", () => {});\n",
    );
    site.write(
        "local/php_interface/b.js",
        "bystrex.on(\"before:page.render\", (ctx) => {\n  ctx.x = ;\n});\n",
    );
    site.write(
        "local/php_interface/ok.js",
        "bystrex.on(\"after:element.save\", async () => {});\n",
    );
    let report = check(site.root()).await;
    let found: Vec<_> = report
        .diagnostics
        .iter()
        .map(|d| (d.code, d.file.as_str(), d.line))
        .collect();
    assert_eq!(
        found,
        [
            ("BX802", "local/php_interface/a.js", Some(2)),
            ("BX801", "local/php_interface/b.js", Some(2))
        ],
        "{:#?}",
        report.diagnostics
    );
    let hint = report.diagnostics[0].hint.clone().unwrap_or_default();
    assert!(hint.contains("\"before:element.save\""), "{hint}");
}
