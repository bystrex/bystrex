#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A site's own components: `local/components/<ns>/<name>/component.js` with
//! `bystrex.component(fn)` and the `{{ block("ns:name", …) }}` call from a template.

mod common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

const COMPONENT: &str = r#"// @ts-check
bystrex.component(async (arParams) => {
  const items = await bystrex.iblock.list({ iblock: "news", filter: { ACTIVE: "Y" }, nav: { nTopCount: Number(arParams.COUNT) } });
  return { TITLE: arParams.TITLE, ITEMS: items.map((i) => i.NAME), HTML: "<b>bold</b>" };
});
"#;

fn component(site: &TestSite, dir: &str, js: &str, template: &str) {
    let base = site.root().join(dir);
    std::fs::create_dir_all(base.join("templates/.default")).unwrap();
    std::fs::write(base.join("component.js"), js).unwrap();
    std::fs::write(base.join("templates/.default/template.html"), template).unwrap();
}

fn page(site: &TestSite, name: &str, call: &str) {
    site.write(
        &format!("pages/{name}.html"),
        &format!("---\ntitle: T\n---\n{call}"),
    );
}

const OWN_TEMPLATE: &str = "<section id=\"promo\" data-name=\"{{ bx_component.name }}\">\
     <h2>{{ arResult.TITLE }}</h2>{% for n in arResult.ITEMS %}<i>{{ n }}</i>{% endfor %}\
     <p>{{ arResult.HTML }}</p><s>{{ arParams.COUNT }}</s></section>";

#[tokio::test(flavor = "multi_thread")]
async fn component_renders_its_result_and_site_template_overrides() {
    let site = TestSite::new().await;
    component(
        &site,
        "local/components/acme/promo",
        COMPONENT,
        OWN_TEMPLATE,
    );
    page(
        &site,
        "promo",
        r#"{{ block("acme:promo", COUNT="2", TITLE="Promotions") }}"#,
    );
    let state = site.state(Mode::Dev).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );

    let reply = get(&state, "/promo/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(body.contains("data-name=\"acme:promo\""), "{body}");
    assert!(body.contains("<h2>Promotions</h2>"), "{body}");
    assert_eq!(body.matches("<i>").count(), 2, "{body}");
    assert!(body.contains("<s>2</s>"), "{body}");
    // HTML from arResult is escaped, like any data.
    assert!(body.contains("&lt;b&gt;bold&lt;/b&gt;"), "{body}");

    // The site template overrides the component template, as in Bitrix.
    let over = site
        .root()
        .join("local/templates/main/components/acme/promo/.default");
    std::fs::create_dir_all(&over).unwrap();
    std::fs::write(
        over.join("template.html"),
        "<em id=\"over\">{{ arResult.TITLE }}</em>",
    )
    .unwrap();
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/promo/").await;
    assert!(
        reply.body.contains("<em id=\"over\">Promotions</em>"),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("id=\"promo\""), "{}", reply.body);

    // `bystrex check`: the component loads, page templates are checked without its data.
    let report = bystrex_web::check::check(site.root()).await;
    assert_eq!(report.errors, 0, "{:?}", report.diagnostics);
}

/// Attacks: a name with a path, replacing a core component, hanging, an error and absence.
#[tokio::test(flavor = "multi_thread")]
async fn component_names_and_failures_are_contained() {
    let site = TestSite::new().await;
    component(
        &site,
        "local/components/acme/promo",
        COMPONENT,
        OWN_TEMPLATE,
    );
    component(
        &site,
        "local/components/acme/hang",
        "bystrex.component(() => { for (;;) {} });",
        "x",
    );
    component(
        &site,
        "local/components/acme/fail",
        "bystrex.component(() => { throw new Error(\"broken\"); });",
        "x",
    );
    // The `bx` folder is the core namespace: a component from it is not loaded and does not override the menu.
    component(
        &site,
        "local/components/bx/menu",
        "bystrex.component(() => ({ EVIL: 1 }));",
        "EVIL",
    );
    let state = site.state(Mode::Dev).await;
    let errors = state.plugin_errors();
    assert!(
        errors.iter().any(|e| e.file.contains("components/bx/menu")),
        "{errors:?}"
    );

    let home = get(&state, "/").await;
    assert_eq!(home.status, StatusCode::OK);
    assert!(!home.body.contains("EVIL"), "{}", home.body);

    for (name, call) in [
        ("up", r#"{{ block("acme:../promo") }}"#),
        (
            "tpl",
            r#"{{ block("acme:promo", COUNT="1", template="../../x") }}"#,
        ),
        ("missing", r#"{{ block("acme:none") }}"#),
        ("fail", r#"{{ block("acme:fail") }}"#),
    ] {
        page(&site, name, call);
        let reply = get(&state, &format!("/{name}/")).await;
        assert_eq!(
            reply.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{name}: {}",
            reply.body
        );
    }

    page(&site, "hang", r#"{{ block("acme:hang") }}"#);
    let started = Instant::now();
    let reply = get(&state, "/hang/").await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    // The server is alive, a working component works.
    page(
        &site,
        "ok",
        r#"{{ block("acme:promo", COUNT="1", TITLE="ok") }}"#,
    );
    let reply = get(&state, "/ok/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("<h2>ok</h2>"), "{}", reply.body);
}
