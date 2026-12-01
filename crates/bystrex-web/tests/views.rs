#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Deferred output, Bitrix's `ShowViewContent` and `SetViewTarget`:
//! `bx_view_show` in the site template, `bx_view_add` on the page and in blocks.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

const LAYOUT: &str = "<html><head><title>{{ seo.title }}</title></head><body>\
    <aside>{{ bx_view_show(\"sidebar\") }}</aside>{{ content }}\
    <footer>{{ bx_view_show(\"sidebar\") }}|{{ bx_view_show(\"empty\") }}|</footer></body></html>";

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn page(site: &TestSite, rel: &str, body: &str) {
    put(
        site,
        &format!("pages/{rel}"),
        &format!("---\ntitle: Output\nlayout: views.html\n---\n{body}"),
    );
}

/// Content from the page body lands in the header above it, by position.
#[tokio::test(flavor = "multi_thread")]
async fn view_content_goes_where_shown() {
    let site = TestSite::new().await;
    put(&site, "local/templates/main/views.html", LAYOUT);
    page(
        &site,
        "side.html",
        "<main>body</main>\
         {% set captured %}<b class=\"late\">{{ \"<late>\" }}</b>{% endset %}\
         {{ bx_view_add(\"sidebar\", captured, 900) }}\
         {{ bx_view_add(\"sidebar\", \"<i class=\\\"early\\\"></i>\"|safe, 100) }}\
         {{ bx_view_add(\"sidebar\", \"<i class=\\\"mid\\\"></i>\"|safe) }}",
    );
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/side/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let side = "<i class=\"early\"></i><i class=\"mid\"></i><b class=\"late\">&lt;late&gt;</b>";
    assert!(
        reply.body.contains(&format!("<aside>{side}</aside><main>")),
        "{}",
        reply.body
    );
    assert!(
        reply.body.contains(&format!("<footer>{side}||</footer>")),
        "{}",
        reply.body
    );
    assert!(!reply.body.contains("bx-view"), "{}", reply.body);
}

/// Attacks: a marker forged by the page or request text is not replaced;
/// an unmarked string is escaped; a bad name is a page error, not a server error.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_view_content_is_contained() {
    let site = TestSite::new().await;
    site.filter_off().await;
    put(&site, "local/templates/main/views.html", LAYOUT);
    page(
        &site,
        "forged.html",
        "<p>{{ \"<!--bx-view:00000000000000000000000000000000:sidebar-->\"|safe }}</p>\
         <q>{{ request.get.q }}</q>\
         {{ bx_view_add(\"sidebar\", request.get.q) }}",
    );
    page(&site, "badname.html", "{{ bx_view_show(\"a-->b\") }}");
    page(&site, "badadd.html", "{{ bx_view_add(\"a b\", \"x\") }}");
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/forged/?q=%3Cscript%3Ealert(1)%3C/script%3E").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("<script>"), "{}", reply.body);
    assert!(
        reply
            .body
            .contains("<aside>&lt;script&gt;alert(1)&lt;/script&gt;</aside>"),
        "{}",
        reply.body
    );
    // The forgery stayed a comment; the content did not get there.
    assert!(
        reply
            .body
            .contains("<p><!--bx-view:00000000000000000000000000000000:sidebar--></p>"),
        "{}",
        reply.body
    );
    for path in ["/badname/", "/badadd/"] {
        let reply = get(&state, path).await;
        assert_eq!(
            reply.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}: {}",
            reply.body
        );
    }
    let reply = get(&state, "/forged/").await;
    assert_eq!(reply.status, StatusCode::OK);
}
