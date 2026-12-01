#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Content → Reference tables" (Highload block): the reference table
//! list, records, "Add record", `highloadblock` module permissions.
//! Attacks: markup in the name, a foreign reference table and record, a file outside
//! the media library, invalid field values, POST without the token and without permission.

mod common;

use axum::http::StatusCode;
use bystrex_db::{groups, project_import, references};
use common::{enc, TestSite};
use serde_json::json;

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn site() -> TestSite {
    let site = TestSite::new().await;
    let doc = json!({"manifest": {"format": 1, "source": "test"}, "records": [
        {"kind": "media", "id": 6, "path": "uf/red.png"},
        {"kind": "reference", "code": "colors", "name": "Colors", "fields": [
            {"code": "UF_FILE", "name": "Image", "type": "file"},
            {"code": "UF_KIND", "name": "Tone", "type": "enum", "values": ["Warm", "Cold"]},
            {"code": "UF_TAGS", "name": "Labels", "type": "string", "multiple": true},
            {"code": "UF_SHOW", "name": "Show", "type": "bool"},
            {"code": "UF_DATE", "name": "Date", "type": "date"}
        ]},
        {"kind": "reference_item", "reference": "colors", "id": 1, "xml_id": "red",
         "name": "Red <script>alert(1)</script>", "sort": 200,
         "props": {"UF_FILE": 6, "UF_KIND": "Warm", "UF_SHOW": true}},
        {"kind": "reference", "code": "sizes", "name": "Sizes"},
        {"kind": "reference_item", "reference": "sizes", "xml_id": "xl", "name": "XL"}
    ]});
    let file = site.root().join("refs.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    let outcome = project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    site.state.reload().await.unwrap();
    site
}

const ROWS: &str = "/bitrix/admin/highloadblock_rows_list.php?ENTITY_ID=colors&lang=ru";
const NEW: &str = "/bitrix/admin/highloadblock_row_edit.php?ENTITY_ID=colors&lang=ru";

#[tokio::test(flavor = "multi_thread")]
async fn reference_items_from_admin() {
    let site = site().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Reference tables") && desk.body.contains("Colors"));

    let index = admin
        .get("/bitrix/admin/highloadblock_index.php?lang=ru")
        .await;
    assert_eq!(index.status, StatusCode::OK, "{}", index.body);
    assert!(index.body.contains("UF_KIND") && index.body.contains("Sizes"));
    let rows = admin.get(ROWS).await;
    assert_eq!(rows.status, StatusCode::OK);
    assert!(!rows.body.contains("<script>alert"), "{}", rows.body);
    assert!(rows.body.contains("Add record"));

    let red = references::by_xml_id(&site.db, "colors", "red")
        .await
        .unwrap()
        .unwrap();
    let edit = format!("{NEW}&ID={}", red.id);
    let shown = admin.get(&edit).await;
    assert!(
        shown
            .body
            .contains("value=\"&#x2f;upload&#x2f;uf&#x2f;red.png\""),
        "{}",
        shown.body
    );
    assert!(!shown.body.contains("<script>alert"));

    // "Add record": values by field type.
    let blue = [
        ("UF_XML_ID", "blue"),
        ("UF_NAME", "Blue"),
        ("UF_SORT", "50"),
        ("UF[UF_FILE][]", "/upload/uf/red.png"),
        ("UF[UF_KIND][]", "Cold"),
        ("UF[UF_TAGS][]", "sea"),
        ("UF[UF_TAGS][]", "sky"),
        ("UF[UF_TAGS][]", ""),
        ("UF[UF_SHOW][]", "N"),
        ("UF[UF_DATE][]", "2026-04-01 09:30:00"),
        ("save", "Y"),
    ];
    let saved = admin.submit(NEW, &form(&blue)).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let item = references::by_xml_id(&site.db, "colors", "blue")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::Value::Object(item.props.clone()),
        json!({"UF_FILE": 6, "UF_KIND": "Cold", "UF_TAGS": ["sea", "sky"],
               "UF_SHOW": false, "UF_DATE": "2026-04-01T09:30:00"})
    );
    assert_eq!(item.sort, 50);

    // Invalid input is not saved.
    for (pairs, error) in [
        (
            vec![("UF_XML_ID", "red"), ("UF_NAME", "Another red")],
            "already taken",
        ),
        (
            vec![("UF_XML_ID", "a\nb"), ("UF_NAME", "x")],
            "external code",
        ),
        (
            vec![
                ("UF_XML_ID", "x1"),
                ("UF_NAME", "x"),
                ("UF[UF_KIND][]", "Green"),
            ],
            "no such option",
        ),
        (
            vec![
                ("UF_XML_ID", "x2"),
                ("UF_NAME", "x"),
                ("UF[UF_FILE][]", "/upload/../../etc/passwd"),
            ],
            "the file is not",
        ),
        (
            vec![
                ("UF_XML_ID", "x3"),
                ("UF_NAME", "x"),
                ("UF[UF_FILE][]", "/etc/passwd"),
            ],
            "the file is not",
        ),
        (
            vec![
                ("UF_XML_ID", "x4"),
                ("UF_NAME", "x"),
                ("UF[UF_DATE][]", "2026-13-01"),
            ],
            "YYYY-MM-DD",
        ),
        (
            vec![
                ("UF_XML_ID", "x5"),
                ("UF_NAME", "x"),
                ("UF_SORT", "hundred"),
            ],
            "integer",
        ),
    ] {
        let reply = admin.submit(NEW, &form(&pairs)).await;
        assert_eq!(reply.status, StatusCode::OK, "{pairs:?}");
        assert!(reply.body.contains(error), "{error}: {}", reply.body);
    }
    assert_eq!(references::count(&site.db, "colors").await.unwrap(), 2);

    // A foreign reference table and a record of another reference table: "not found".
    let xl = references::by_xml_id(&site.db, "sizes", "xl")
        .await
        .unwrap()
        .unwrap();
    let foreign = format!("{NEW}&ID={}", xl.id);
    assert_eq!(admin.get(&foreign).await.status, StatusCode::NOT_FOUND);
    let blocked = admin
        .submit(
            &foreign,
            &form(&[("UF_XML_ID", "xl"), ("UF_NAME", "break-in")]),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::NOT_FOUND);
    let path = "/bitrix/admin/highloadblock_rows_list.php?ENTITY_ID=../etc&lang=ru";
    assert_eq!(admin.get(path).await.status, StatusCode::NOT_FOUND);
    admin
        .submit(ROWS, &format!("row_action=delete:{}", xl.id))
        .await;
    assert!(references::get(&site.db, xl.id).await.unwrap().is_some());

    // Without the form token: refused.
    let no_token = admin
        .post(ROWS, &format!("row_action=delete:{}", item.id))
        .await;
    assert_ne!(no_token.status, StatusCode::SEE_OTHER);
    assert!(references::get(&site.db, item.id).await.unwrap().is_some());

    // Permission R: records are visible, changes are not allowed; without permission: refused.
    let readers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Reference tables: read".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, readers, &[("highloadblock".into(), "R".into())])
        .await
        .unwrap();
    site.user("reader", &[readers]).await;
    let mut reader = site.login("reader").await;
    assert_eq!(reader.get(ROWS).await.status, StatusCode::OK);
    let denied = reader
        .submit(ROWS, &format!("row_action=delete:{}", item.id))
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    let denied = reader
        .submit(NEW, &form(&[("UF_XML_ID", "r"), ("UF_NAME", "r")]))
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    site.user("nobody", &[]).await;
    let mut nobody = site.login_any("nobody").await;
    assert_ne!(nobody.get(ROWS).await.status, StatusCode::OK);

    // Deleting a record.
    let gone = admin
        .submit(ROWS, &format!("row_action=delete:{}", item.id))
        .await;
    assert_eq!(gone.status, StatusCode::SEE_OTHER);
    assert!(references::get(&site.db, item.id).await.unwrap().is_none());
}
