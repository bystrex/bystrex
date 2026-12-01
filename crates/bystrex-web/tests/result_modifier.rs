#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `result_modifier.js` in a component template folder: edits `arResult` before
//! the template, like `result_modifier.php` in Bitrix.

mod common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

const FOLDER: &str = "local/templates/main/components/bx/news.list/mod";

const TEMPLATE: &str = "<ul id=\"mod\" data-extra=\"{{ arResult.EXTRA }}\">\
     {% for _, item in arResult.ITEMS|bx_pairs %}<li>{{ item.NAME }}</li>{% endfor %}</ul>";

/// Changes the object in place and adds a key; no return needed.
const MODIFIER: &str = r#"// @ts-check
bystrex.resultModifier((arResult, arParams) => {
  arResult.EXTRA = "<i>" + arParams.NEWS_COUNT + "</i>";
  for (const item of arResult.ITEMS) item.NAME = item.NAME.toUpperCase();
});
"#;

fn setup(site: &TestSite, folder: &str, modifier: &str) {
    let dir = site.root().join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("template.html"), TEMPLATE).unwrap();
    std::fs::write(dir.join("result_modifier.js"), modifier).unwrap();
}

fn page(site: &TestSite, name: &str, template: &str) {
    site.write(
        &format!("pages/{name}.html"),
        &format!(
            "---\ntitle: Feed\n---\n\
             {{{{ block(\"bx:news.list\", IBLOCK_ID=\"news\", NEWS_COUNT=2, template=\"{template}\") }}}}"
        ),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn modifier_changes_result_before_template() {
    let site = TestSite::new().await;
    setup(&site, FOLDER, MODIFIER);
    page(&site, "lenta", "mod");
    let state = site.state(Mode::Dev).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(body.contains("<li>NEW OFFICE OPENING</li>"), "{body}");
    // HTML added by the handler is escaped, like any data.
    assert!(
        body.contains("data-extra=\"&lt;i&gt;2&lt;/i&gt;\""),
        "{body}"
    );

    // An own component: the handler in `templates/.default/` next to the component.
    let own = site.root().join("local/components/acme/promo");
    std::fs::create_dir_all(own.join("templates/.default")).unwrap();
    std::fs::write(
        own.join("component.js"),
        "bystrex.component(() => ({ TITLE: \"promotions\" }));",
    )
    .unwrap();
    std::fs::write(
        own.join("templates/.default/template.html"),
        "<h2>{{ arResult.TITLE }}</h2>",
    )
    .unwrap();
    std::fs::write(
        own.join("templates/.default/result_modifier.js"),
        "bystrex.resultModifier((r) => ({ TITLE: r.TITLE + \"!\" }));",
    )
    .unwrap();
    site.write(
        "pages/promo.html",
        "---\ntitle: T\n---\n{{ block(\"acme:promo\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/promo/").await;
    assert!(
        reply.body.contains("<h2>promotions!</h2>"),
        "{}",
        reply.body
    );

    // `bystrex check`: the `EXTRA` key appears only after the handler, so
    // in a trial render the block with a handler is output empty instead of failing.
    let report = bystrex_web::check::check(site.root()).await;
    assert_eq!(report.errors, 0, "{:?}", report.diagnostics);
}

/// Attacks: a foreign folder's handler is not called; an invalid result, hanging
/// and a hidden folder do not crash the server or replace the data.
#[tokio::test(flavor = "multi_thread")]
async fn modifier_failures_are_contained() {
    let site = TestSite::new().await;
    setup(&site, FOLDER, MODIFIER);
    // The shared `.default` with the same template: the site template wins, its handler does not.
    setup(
        &site,
        "local/templates/.default/components/bx/news.list/mod",
        "bystrex.resultModifier((r) => { r.EXTRA = \"SHARED\"; });",
    );
    setup(
        &site,
        "local/templates/main/components/bx/news.list/arr",
        "bystrex.resultModifier(() => [1, 2]);",
    );
    setup(
        &site,
        "local/templates/main/components/bx/news.list/hang",
        "bystrex.resultModifier(() => { for (;;) {} });",
    );
    setup(
        &site,
        "local/templates/main/components/bx/news.list/silent",
        "// forgot to declare",
    );
    setup(
        &site,
        "local/templates/main/components/bx/news.list/.hidden",
        "bystrex.resultModifier((r) => { r.EXTRA = \"HIDDEN\"; });",
    );
    let state = site.state(Mode::Dev).await;
    let errors = state.plugin_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0]
        .file
        .ends_with("news.list/silent/result_modifier.js"));

    page(&site, "lenta", "mod");
    let reply = get(&state, "/lenta/").await;
    assert!(!reply.body.contains("SHARED"), "{}", reply.body);
    assert!(reply.body.contains("NEW OFFICE OPENING"), "{}", reply.body);

    page(&site, "arr", "arr");
    let reply = get(&state, "/arr/").await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );

    page(&site, "hang", "hang");
    let started = Instant::now();
    let reply = get(&state, "/hang/").await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );
    assert!(started.elapsed() < Duration::from_secs(5));

    // After the errors the handlers work.
    let reply = get(&state, "/lenta/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("NEW OFFICE OPENING"), "{}", reply.body);
}
