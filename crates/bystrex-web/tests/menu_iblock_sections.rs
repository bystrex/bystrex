#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Infoblock sections in a menu (`sections` in the menu file, the migration of
//! `bitrix:menu.sections` from `.menu_ext.php`): the import `menu` record gives
//! a menu file, `bx:menu` appends active sections after the items up to
//! the given depth. In `arResult` they are as in Bitrix: a flat list,
//! `DEPTH_LEVEL` is the section level for any `MAX_LEVEL`, `PARAMS` with
//! `FROM_IBLOCK`. Attack: a section name with markup comes out as text,
//! an inactive section and its subsections are not shown.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};
use serde_json::{json, Value};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn dumped(body: &str, id: &str) -> Value {
    let start = format!("<pre id=\"{id}\">");
    let tail = body
        .split(&start)
        .nth(1)
        .unwrap_or_else(|| panic!("{body}"));
    let json = tail.split("</pre>").next().unwrap();
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn iblock_sections_follow_menu_items() {
    let site = TestSite::new().await;
    let records = json!({
        "manifest": {"format": 1, "source": "synthetic", "counts": {"section": 3}},
        "records": [
            {"kind": "section", "iblock": "news", "id": 13, "xml_id": "s-x", "code": "zlo",
             "sort": 300, "name": "<img src=x onerror=alert(1)>"},
            {"kind": "section", "iblock": "news", "id": 14, "xml_id": "s-off", "code": "off",
             "sort": 400, "name": "Hidden", "active": false},
            {"kind": "section", "iblock": "news", "id": 15, "xml_id": "s-under", "code": "under",
             "parent_xml_id": "s-off", "name": "Under hidden"},
            {"kind": "menu", "type": "side", "dir": "/", "items": [{"title": "Home", "url": "/"}],
             "sections": {"iblock": "news", "depth": 2}}
        ]
    });
    let file = site.root().join("menu.json");
    std::fs::write(&file, records.to_string()).unwrap();
    let outcome = bystrex_db::project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    put(
        &site,
        "local/templates/main/components/bx/menu/dump/template.html",
        "{{ arResult|tojson }}",
    );
    put(
        &site,
        "pages/side.html",
        "---\ntitle: Menu\n---\n\
         <pre id=\"flat\">{{ block(\"bx:menu\", template=\"dump\", ROOT_MENU_TYPE=\"side\") }}</pre>",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/side/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let rows = dumped(&reply.body, "flat");
    let rows = rows.as_array().unwrap();
    let got: Vec<(String, u64, bool)> = rows
        .iter()
        .map(|r| {
            (
                r["TEXT"].as_str().unwrap().to_owned(),
                r["DEPTH_LEVEL"].as_u64().unwrap(),
                r["IS_PARENT"].as_bool().unwrap(),
            )
        })
        .collect();
    let want = [
        ("Home", 1, false),
        ("Company news", 1, true),
        ("Year 2026", 2, false),
        ("Industry news", 1, false),
        ("&lt;img src=x onerror=alert(1)&gt;", 1, false),
    ];
    let want: Vec<(String, u64, bool)> = want
        .iter()
        .map(|(t, d, p)| ((*t).to_owned(), *d, *p))
        .collect();
    assert_eq!(got, want);
    assert_eq!(
        rows[1]["PARAMS"],
        json!({"FROM_IBLOCK": true, "IS_PARENT": true, "DEPTH_LEVEL": 1})
    );
    assert_eq!(rows[1]["LINK"], "/news/company/");
    assert_eq!(rows[2]["ADDITIONAL_LINKS"], json!(["/news/company/2026/"]));
    assert!(!reply.body.contains("<img src=x"), "{}", reply.body);
    assert!(!reply.body.contains("Hidden"), "{}", reply.body);
    assert!(!reply.body.contains("Under hidden"), "{}", reply.body);
}
