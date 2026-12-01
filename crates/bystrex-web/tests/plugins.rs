#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Plugins: a hanging plugin does not crash the server,
//! an `after:*` event is delivered even after a process restart.

mod common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use bystrex_db::queue;
use bystrex_web::Mode;
use common::{get, TestSite};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn hanging_plugin_does_not_break_pages() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/a_hang.js",
        "// @ts-check\nbystrex.on(\"before:page.render\", (ctx) => { ctx.hang = true; for (;;) {} });",
    );
    site.write(
        "local/php_interface/b_title.js",
        "bystrex.on(\"before:page.render\", (ctx) => { ctx.seo.title = \"From a plugin\"; });",
    );
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    for _ in 0..3 {
        let started = Instant::now();
        let reply = get(&state, "/").await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(
            reply.body.contains("<title>From a plugin"),
            "{}",
            reply.body
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_errors_stop_serve_but_not_dev() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/broken.js",
        "bystrex.on(\"before:page.rendr\", () => {});",
    );
    let error = bystrex_web::AppState::new(site.root(), site.db.clone(), Mode::Serve)
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("broken.js:1"), "{error}");
    let state = site.state(Mode::Dev).await;
    assert_eq!(state.plugin_errors().len(), 1);
    assert_eq!(get(&state, "/").await.status, StatusCode::OK);
}

async fn wait_for(mut check: impl AsyncFnMut() -> bool) {
    let started = Instant::now();
    while !check().await {
        assert!(started.elapsed() < Duration::from_secs(5), "did not wait");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn after_events_survive_restart() {
    let site = TestSite::new().await;
    // The event is written to the database, and the process ended before running it.
    queue::push(site.db.write(), "after:element.save", &json!({"id": 42}))
        .await
        .unwrap();
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/notify.js",
        "bystrex.on(\"after:element.save\", async (ctx) => {\n\
           if (ctx.id === 42) throw new Error(\"received \" + ctx.id);\n\
         });",
    );
    // A new process: the queue worker hands the event to the plugin.
    let state = site.state(Mode::Serve).await;
    let db = site.db.clone();
    wait_for(async || {
        let rows = queue::all(&db, 10).await.unwrap();
        rows.first().is_some_and(|r| r.attempts == 1)
    })
    .await;
    let rows = queue::all(&db, 10).await.unwrap();
    let error = rows[0].last_error.clone().unwrap_or_default();
    assert!(error.contains("received 42"), "{error}");
    assert!(!rows[0].failed);

    // A successfully processed event is removed from the queue.
    state
        .emit_after("after:element.save", &json!({"id": 7}))
        .await
        .unwrap();
    wait_for(async || queue::all(&db, 10).await.unwrap().len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_lists_elements_with_bitrix_filter() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/latest.js",
        "bystrex.on(\"before:page.render\", (ctx) => {\n\
           const [last] = bystrex.iblock.list({ iblock: \"news\", filter: { ACTIVE: \"Y\" },\n\
             order: { ACTIVE_FROM: \"desc\" }, select: [\"NAME\"], nav: { nTopCount: 1 } });\n\
           const total = bystrex.iblock.count({ iblock: \"news\", filter: { \"!CODE\": \"chernovik\" } });\n\
           const page = bystrex.iblock.page({ iblock: \"news\", select: [\"ID\"], nav: { nPageSize: 2 } });\n\
           ctx.seo.title = `${last.NAME} | ${total} | ${page.rows.length}/${page.nav.record_count}`;\n\
         });",
    );
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    // Under the load of neighboring tests (a hanging plugin occupies a core) the call
    // may not fit into the 50 ms of the synchronous handler, and then the page
    // comes out without it. The selection is checked, not the time: several attempts.
    let expected = "<title>New office opening | 3 | 2/4";
    let mut reply = get(&state, "/").await;
    for _ in 0..10 {
        if reply.body.contains(expected) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        reply = get(&state, "/").await;
    }
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains(expected), "{}", reply.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_writes_elements_through_events() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/guard.js",
        "bystrex.on(\"before:element.save\", (ctx) => {\n\
           if (ctx.fields.CODE === \"stop\") return ctx.cancel(\"Stop\");\n\
           ctx.fields.NAME = ctx.fields.NAME + \" (ed.)\";\n\
         });",
    );
    site.write(
        "local/php_interface/writer.js",
        "bystrex.on(\"after:form.submit\", () => {\n\
           const id = bystrex.iblock.add({ IBLOCK_ID: 7, NAME: \"Audit\", CODE: \"audit-2\",\n\
             PROPERTY_VALUES: { DURATION: \"3\" } });\n\
           const el = bystrex.iblock.get(id);\n\
           let refused = \"\";\n\
           try { bystrex.iblock.add({ IBLOCK_ID: 7, NAME: \"\", CODE: \"stop\" }); }\n\
           catch (e) { refused = e.message.replaceAll(\"<br>\", \"/\"); }\n\
           const missing = bystrex.iblock.update(999999, { NAME: \"x\" });\n\
           const sorted = bystrex.iblock.update(id, { SORT: 7 });\n\
           bystrex.iblock.delete(id);\n\
           throw new Error(`result ${el.NAME}|${el.PROPERTIES.DURATION}|${el.DETAIL_PAGE_URL}|${refused}|${missing}|${sorted}|${bystrex.iblock.get(id)}`);\n\
         });",
    );
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    state
        .emit_after("after:form.submit", &json!({}))
        .await
        .unwrap();
    let db = site.db.clone();
    let summary = async || {
        let rows = queue::all(&db, 50).await.unwrap();
        rows.into_iter()
            .find(|r| r.name == "after:form.submit" && r.attempts > 0)
            .and_then(|r| r.last_error)
    };
    wait_for(async || summary().await.is_some()).await;
    let error = summary().await.unwrap();
    assert!(
        error.contains(
            "result Audit (ed.)|3|/services/audit-2/|The name is not entered./Stop/|false|true|null"
        ),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_writes_reach_site_search() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write(
        "local/php_interface/catalog.js",
        "bystrex.on(\"after:form.submit\", (ctx) => {\n\
           if (ctx.op === \"add\") {\n\
             bystrex.iblock.add({ IBLOCK_ID: 7, NAME: \"Quantum audit\", CODE: \"quantum\",\n\
               PREVIEW_TEXT: \"Site check\" });\n\
           } else {\n\
             const rows = bystrex.iblock.list({ iblock: \"services\", filter: { CODE: \"quantum\" } });\n\
             rows.forEach((row) => bystrex.iblock.delete(row.ID));\n\
           }\n\
         });",
    );
    let state = site.state(Mode::Serve).await;
    let query = "/search/?q=quantum";
    assert!(!get(&state, query).await.body.contains("/services/quantum/"));

    state
        .emit_after("after:form.submit", &json!({"op": "add"}))
        .await
        .unwrap();
    // A new element is visible in search without `bystrex reindex`.
    wait_for(async || get(&state, query).await.body.contains("/services/quantum/")).await;

    state
        .emit_after("after:form.submit", &json!({"op": "delete"}))
        .await
        .unwrap();
    wait_for(async || !get(&state, query).await.body.contains("/services/quantum/")).await;
}
