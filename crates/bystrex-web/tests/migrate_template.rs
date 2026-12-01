#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate template`: a Bitrix-style template from
//! `fixtures/legacy/` is translated without manual edits and rendered on a page
//! in strict mode; data and parameters do not bypass escaping.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, repo, TestSite};

const FOLDER: &str = "local/templates/main/components/bx/news.list/flat";

/// The sample site with the translated `news.list/flat` template.
async fn site() -> TestSite {
    let site = TestSite::new().await;
    let report = bystrex_migrate::convert_dir(
        &repo().join("fixtures/legacy/news.list/flat"),
        &site.root().join(FOLDER),
        false,
    )
    .unwrap();
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    // The legacy fixture keeps its phrases in `lang/ru`, so the site speaks Russian.
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("lang = \"en\"", "lang = \"ru\"")).unwrap();
    site
}

fn page(site: &TestSite, args: &str) {
    site.write(
        "pages/lenta.html",
        &format!(
            "---\ntitle: Feed\n---\n\
             {{{{ block(\"bx:news.list\", IBLOCK_ID=\"news\", NEWS_COUNT=5, PROPERTY_CODE=[\"SOURCE\"]{args}) }}}}"
        ),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn converted_template_renders_in_strict_mode() {
    let site = site().await;
    page(&site, ", template=\"flat\", PAGER_TITLE=\"News\"");
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(body.contains("class=\"demo-news\""), "{body}");
    assert!(body.contains("Year in review"), "{body}");
    // A property from `DISPLAY_PROPERTIES` and a phrase from `lang/ru.toml` with substitution.
    assert!(body.contains("class=\"demo-prop\""), "{body}");
    assert!(body.contains("More in “News”"), "{body}");
    // `CIBlockFormatProperties::DateFormat`, `urlencode`, `CUtil::JSEscape`.
    assert!(
        body.contains("<time class=\"demo-long-date\">25 декабря 2025</time>"),
        "{body}"
    );
    assert!(body.contains("title=News&amp;raw="), "{body}");
    assert!(body.contains("window.pageTitle = 'News';"), "{body}");
    // A loop with a counter: `for ($i = 0; $i < count(…); $i++)`.
    let index = &body[body.find("demo-index").unwrap()..];
    let index = &index[..index.find("</ol>").unwrap()];
    assert!(index.contains("<li>Year in review</li>"), "{index}");
    // The edit area identifier is as in Bitrix: `bx_<crc32>_<ID>`.
    assert!(body.contains("id=\"bx_"), "{body}");
    // The template's `style.css` goes into `<head>` before the site template styles, once.
    let head = &body[..body.find("</head>").unwrap()];
    let css = "/local/templates/main/components/bx/news.list/flat/style.css?";
    assert_eq!(head.matches(css).count(), 1, "{head}");
    assert!(head.find(css) < head.find("template_styles.css"), "{head}");
    // Default flags: no top navigation, bottom navigation present,
    // element links present; a missing parameter is not equal to "Y".
    assert!(!body.contains("demo-top"), "{body}");
    assert!(body.contains("demo-bottom"), "{body}");
    assert!(!body.contains("demo-nolink"), "{body}");
    assert!(!body.contains("demo-extra"), "{body}");
    page(
        &site,
        ", template=\"flat\", DISPLAY_TOP_PAGER=\"Y\", DISPLAY_BOTTOM_PAGER=\"N\", SHOW_EXTRA=\"Y\"",
    );
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("demo-top"), "{}", reply.body);
    assert!(!reply.body.contains("demo-bottom"), "{}", reply.body);
    assert!(reply.body.contains("demo-extra"), "{}", reply.body);
    // `check` knows the component template data: `arResult`, `arParams` are not BX506.
    let check = bystrex_web::check(site.root()).await;
    let stray: Vec<_> = check
        .diagnostics
        .iter()
        .filter(|d| d.file.contains("news.list/flat"))
        .collect();
    assert!(stray.is_empty(), "{stray:#?}");
    // `if (empty($arResult["ITEMS"])) return;`: without elements the template is empty.
    site.write(
        "pages/lenta.html",
        "---\ntitle: Feed\n---\n<p>before</p>{{ block(\"bx:news.list\", IBLOCK_ID=\"news\", template=\"flat\", PARENT_SECTION=999999) }}<p>after</p>",
    );
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("<p>after</p>"), "{}", reply.body);
    assert!(!reply.body.contains("demo-news"), "{}", reply.body);
    // The default template is not replaced: without `template=` the built-in one is output.
    page(&site, "");
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("demo-news"), "{}", reply.body);
}

/// Attack: markup in component parameters is escaped both in the output and in
/// phrase substitution; the template name does not lead outside the component folder.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_params_and_template_names() {
    let site = site().await;
    page(
        &site,
        ", template=\"flat\", PAGER_TITLE=\"<script>alert(1)</script>\"",
    );
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("<script>alert(1)"), "{}", reply.body);
    assert!(
        reply.body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{}",
        reply.body
    );

    // A JS string and an address: quotes, `</script>` and spaces do not escape the literal.
    page(
        &site,
        ", template=\"flat\", PAGER_TITLE=\"x' + alert(2) + '</script><b a=\\\"1\\\">\"",
    );
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(
        body.contains(
            "window.pageTitle = 'x\\u0027 + alert(2) + \\u0027\\u003c/script\\u003e\\u003cb a=\\u00221\\u0022\\u003e';"
        ),
        "{body}"
    );
    assert!(!body.contains("pageTitle = 'x' +"), "{body}");
    assert!(
        body.contains("title=x%27+%2B+alert%282%29+%2B+%27%3C%2Fscript%3E%3Cb+a%3D%221%22%3E&amp;raw=x%27%20%2B%20"),
        "{body}"
    );

    // A secret next to the component folder: a path from `template=` does not lead to it.
    site.write(
        "local/templates/main/components/bx/news.list/template.html",
        "SECRET",
    );
    for bad in ["..", "../flat", "flat/../..", "/etc", "%2e%2e"] {
        page(&site, &format!(", template=\"{bad}\""));
        // Production mode caches pages, so each attempt gets its own.
        let state = site.state(Mode::Serve).await;
        let reply = get(&state, "/lenta/").await;
        assert!(!reply.body.contains("SECRET"), "{bad}: {}", reply.body);
        assert!(!reply.body.contains("demo-news"), "{bad}: {}", reply.body);
    }
}

/// An untranslated place is not lost: a `MIGRATE:` comment stays in the template,
/// the page is output without it, `bystrex check` shows warning BX507.
#[tokio::test(flavor = "multi_thread")]
async fn leftovers_are_reported_by_check() {
    let site = TestSite::new().await;
    let src = tempfile::tempdir().unwrap();
    std::fs::write(
        src.path().join("template.php"),
        "<ul class=\"demo-loop\">\n<?php while ($i < 3) { echo $i; } ?>\n</ul>\n",
    )
    .unwrap();
    let report =
        bystrex_migrate::convert_dir(src.path(), &site.root().join(FOLDER), false).unwrap();
    assert_eq!(report.notes.len(), 1, "{:?}", report.notes);

    page(&site, ", template=\"flat\"");
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("demo-loop"), "{}", reply.body);
    assert!(!reply.body.contains("MIGRATE"), "{}", reply.body);

    let check = bystrex_web::check(site.root()).await;
    let found: Vec<_> = check
        .diagnostics
        .iter()
        .filter(|d| d.code == "BX507")
        .collect();
    assert_eq!(found.len(), 1, "{:#?}", check.diagnostics);
    assert!(found[0].file.ends_with("news.list/flat/template.html"));
    assert_eq!(found[0].line, Some(2));
    assert!(found[0].message.contains("while"), "{}", found[0].message);
}
