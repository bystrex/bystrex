#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The core blocks `bx:menu` and `bx:breadcrumbs` called Bitrix-style:
//! `bitrix:menu` parameters are accepted, the template gets `arResult` and `arParams`
//! shaped like Bitrix components.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

const MENU: &str = "[[item]]\ntitle = \"Home\"\nurl = \"/\"\n\n\
     [[item]]\ntitle = \"<script>x</script>\"\nurl = \"/compat/\"\n";

const MENU_TPL: &str = "<nav id=\"m\">{% for _, i in arResult|bx_pairs %}\
     <a href=\"{{ i.LINK|safe }}\" data-sel=\"{{ i.SELECTED }}\" data-depth=\"{{ i.DEPTH_LEVEL }}\">\
     {{ i.TEXT|safe }}</a>{% endfor %}|{{ arParams.ROOT_MENU_TYPE }}</nav>";

const CHAIN_TPL: &str =
    "<ol id=\"c\">{% for _, c in arResult|bx_pairs %}<li>{{ c.TITLE|safe }}</li>{% endfor %}</ol>";

fn setup(site: &TestSite) {
    for (rel, text) in [
        ("menu/compat.toml", MENU),
        (
            "local/templates/main/components/bx/menu/top/template.html",
            MENU_TPL,
        ),
        (
            "local/templates/main/components/bx/breadcrumbs/trail/template.html",
            CHAIN_TPL,
        ),
    ] {
        let path = site.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn page(site: &TestSite, name: &str, body: &str) {
    site.write(
        &format!("pages/{name}.html"),
        &format!("---\ntitle: Compatibility\n---\n{body}"),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrix_shaped_menu_and_chain() {
    let site = TestSite::new().await;
    setup(&site);
    page(
        &site,
        "compat",
        "{{ block(\"bx:menu\", template=\"top\", ROOT_MENU_TYPE=\"compat\", MAX_LEVEL=\"1\", \
         MENU_CACHE_TYPE=\"A\", MENU_CACHE_TIME=\"3600\", MENU_CACHE_GET_VARS=[], USE_EXT=\"N\", \
         ALLOW_MULTI_SELECT=\"N\", CACHE_TYPE=\"A\", COMPONENT_TEMPLATE=\"top\") }}\
         {{ block(\"bx:breadcrumb\", template=\"trail\", START_FROM=\"0\", PATH=\"\", SITE_ID=site.id) }}",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/compat/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(
        body.contains("<a href=\"/\" data-sel=\"False\" data-depth=\"1\">Home</a>"),
        "{body}"
    );
    // The item text is escaped once: the Bitrix template outputs it as is.
    assert!(
        body.contains(
            "<a href=\"/compat/\" data-sel=\"True\" data-depth=\"1\">&lt;script&gt;x&lt;/script&gt;</a>"
        ),
        "{body}"
    );
    assert!(body.contains("|compat</nav>"), "{body}");
    assert!(body.contains("<ol id=\"c\"><li>"), "{body}");
    assert!(body.contains("<li>Compatibility</li></ol>"), "{body}");
    assert!(!body.contains("<script>x"), "{body}");
}

/// Attacks: an unknown parameter and leaving the template folder are still errors,
/// and the server keeps working after them.
#[tokio::test(flavor = "multi_thread")]
async fn bitrix_params_do_not_open_holes() {
    let site = TestSite::new().await;
    setup(&site);
    page(
        &site,
        "unknown",
        "{{ block(\"bx:menu\", ROOT_MENU_TYPE=\"compat\", EVIL=\"1\") }}",
    );
    page(
        &site,
        "escape",
        "{{ block(\"bx:menu\", name=\"compat\", template=\"../../../../etc\") }}",
    );
    page(
        &site,
        "chain",
        "{{ block(\"bx:breadcrumb\", template=\"../top\") }}",
    );
    page(
        &site,
        "ok",
        "{{ block(\"bx:menu\", ROOT_MENU_TYPE=\"compat\") }}",
    );
    let state = site.state(Mode::Serve).await;
    for path in ["/unknown/", "/escape/", "/chain/"] {
        let reply = get(&state, path).await;
        assert_eq!(
            reply.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}: {}",
            reply.body
        );
        assert!(!reply.body.contains("root:"), "{}", reply.body);
    }
    let reply = get(&state, "/ok/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
}
