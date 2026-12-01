#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Adding, changing and deleting elements: error texts and their order,
//! change rules and the "after" event in the queue.

use bystrex_core::sites::SiteDirs;
use std::path::PathBuf;

use bystrex_core::migrate::{PropertyRecord, Record};
use bystrex_core::schema::{IblockHeader, IblockSchema};
use bystrex_db::element_write::{self, Prepared};
use bystrex_db::{elements, iblocks, import, queue, Db};
use serde_json::{json, Map, Value};

/// The site from `fixtures/migrate.json`; "News" has unique codes,
/// a required preview and the required "Source" property turned on.
async fn site() -> Db {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let records = file["records"].as_array().unwrap().clone();
    let mut schemas: Vec<IblockSchema> = Vec::new();
    for r in &records {
        match r["kind"].as_str().unwrap() {
            "iblock" => {
                let mut header = r.clone();
                header.as_object_mut().unwrap().remove("kind");
                let mut header: IblockHeader = serde_json::from_value(header).unwrap();
                if header.code == "news" {
                    header.code_unique = true;
                    header.required_fields = vec!["PREVIEW_TEXT".into()];
                }
                schemas.push(IblockSchema {
                    header,
                    properties: Vec::new(),
                    landings: Vec::new(),
                    file: String::new(),
                });
            }
            "property" => {
                let mut record: PropertyRecord = serde_json::from_value(r.clone()).unwrap();
                record.property.required = record.property.code == "SOURCE";
                let schema = schemas
                    .iter_mut()
                    .find(|s| s.header.code == record.iblock)
                    .unwrap();
                schema.properties.push(record.property);
            }
            _ => {}
        }
    }
    let db = Db::memory().await.unwrap();
    let records = records.into_iter().map(Record::from_value);
    let report = import::run(&db, records).await.unwrap();
    assert_eq!(report.error_count, 0, "{:?}", report.errors);
    iblocks::sync(&db, &schemas, &SiteDirs::default(), &[])
        .await
        .unwrap();
    db
}

fn fields(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

async fn prepare(db: &Db, id: Option<i64>, value: Value) -> Prepared {
    element_write::prepare(db, id, &fields(value))
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn errors_follow_bitrix_texts_and_order() {
    let db = site().await;
    let no_iblock = prepare(&db, None, json!({"NAME": "No infoblock"})).await;
    assert_eq!(
        no_iblock.message(None).unwrap(),
        "Invalid information block code.<br>Invalid information block code.<br>"
    );
    let wrong = prepare(&db, None, json!({"IBLOCK_ID": 999, "NAME": "x"})).await;
    assert_eq!(
        wrong.message(None).unwrap(),
        "Invalid information block code.<br>"
    );

    let all = prepare(
        &db,
        None,
        json!({"IBLOCK_ID": 3, "NAME": "", "ACTIVE_FROM": "2026-01-01", "ACTIVE_TO": "32.01.2026",
               "CODE": "YEAR-IN-REVIEW", "PROPERTY_VALUES": {"SOURCE": ""}}),
    )
    .await;
    assert_eq!(
        all.message(Some("Stop")).unwrap(),
        "The name is not entered.<br>Invalid format of the active-from date.<br>\
         Invalid format of the active-to date.<br>\
         An element with this symbolic code already exists.<br>\
         Required field \"Preview text\" is not filled in.<br>\
         Required property \"Source\" is not filled in.<br>Stop<br>"
    );
    // A handler refusal without text.
    let ok = prepare(
        &db,
        None,
        json!({"IBLOCK_ID": 3, "NAME": "x", "PREVIEW_TEXT": "a"}),
    )
    .await;
    assert_eq!(ok.message(None), None);
    assert_eq!(ok.message(Some("")).unwrap(), "Unknown error.<br>");

    // A change checks only what is passed; the element's own code does not count as taken.
    let update = prepare(&db, Some(85), json!({"CODE": "year-in-review", "SORT": 5})).await;
    assert_eq!(update.message(None), None);
    let cleared = prepare(&db, Some(85), json!({"PREVIEW_TEXT": "", "NAME": ""})).await;
    assert_eq!(
        cleared.message(None).unwrap(),
        "The name is not entered.<br>Required field \"Preview text\" is not filled in.<br>"
    );
    // A nonexistent element: refused without checks or events.
    assert!(
        element_write::prepare(&db, Some(9999), &fields(json!({"NAME": "x"})))
            .await
            .unwrap()
            .is_none()
    );
    // "Services" does not have unique codes turned on: duplicates are allowed.
    let dup = prepare(
        &db,
        None,
        json!({"IBLOCK_ID": 7, "NAME": "x", "CODE": "site-audit"}),
    )
    .await;
    assert_eq!(dup.message(None), None);
}

#[tokio::test]
async fn add_update_delete_write_element_and_queue_event() {
    let db = site().await;
    let input = fields(json!({
        "IBLOCK_ID": 3, "NAME": "New office", "CODE": "new-office", "PREVIEW_TEXT": "Preview",
        "ACTIVE_FROM": "01.03.2026 10:00", "IBLOCK_SECTION": [12, 11], "IBLOCK_SECTION_ID": 11,
        "PROPERTY_VALUES": {"SOURCE": "Press office", "TAGS": {"n0": {"VALUE": "office"}, "n1": "news"}},
    }));
    let prepared = element_write::prepare(&db, None, &input)
        .await
        .unwrap()
        .unwrap();
    let id = element_write::save(
        &db,
        &prepared,
        &input,
        &SiteDirs::default(),
        Some("after:element.save"),
    )
    .await
    .unwrap();
    let row = elements::by_id(&db, id).await.unwrap().unwrap();
    assert_eq!(row.url.as_deref(), Some("/news/company/2026/new-office/"));
    assert_eq!(row.section_id, Some(11));
    assert_eq!(row.xml_id.as_deref(), Some(id.to_string().as_str()));
    assert_eq!(row.active_from.as_deref(), Some("2026-03-01 10:00:00"));
    assert!(row.active);
    assert_eq!(
        Value::Object(row.props_map()),
        json!({"SOURCE": "Press office", "TAGS": ["office", "news"]})
    );
    let events = queue::all(&db, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, "after:element.save");
    let data = events[0].data();
    assert_eq!(data["iblock"], "news");
    assert_eq!(data["result"], id);
    assert_eq!(data["fields"]["ID"], id);
    assert_eq!(data["fields"]["NAME"], "New office");

    // Change: the passed fields; `PROPERTY_VALUES` replaces the properties entirely.
    let change = fields(json!({"SORT": 111, "PROPERTY_VALUES": {"SOURCE": "Editorial team"}}));
    let prepared = element_write::prepare(&db, Some(id), &change)
        .await
        .unwrap()
        .unwrap();
    element_write::save(&db, &prepared, &change, &SiteDirs::default(), None)
        .await
        .unwrap();
    let row = elements::by_id(&db, id).await.unwrap().unwrap();
    assert_eq!((row.name.as_str(), row.sort), ("New office", 111));
    assert_eq!(
        Value::Object(row.props_map()),
        json!({"SOURCE": "Editorial team"})
    );
    assert_eq!(
        row.section_id,
        Some(11),
        "without sections, the link fields keep their values"
    );

    // Validation errors prevent the write.
    let bad = fields(json!({"NAME": ""}));
    let prepared = element_write::prepare(&db, Some(id), &bad)
        .await
        .unwrap()
        .unwrap();
    assert!(
        element_write::save(&db, &prepared, &bad, &SiteDirs::default(), None)
            .await
            .is_err()
    );

    let deleted = element_write::delete(&db, id, Some("after:element.delete"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(deleted["CODE"], "new-office");
    assert!(elements::by_id(&db, id).await.unwrap().is_none());
    let events = queue::all(&db, 10).await.unwrap();
    assert_eq!(events.last().unwrap().name, "after:element.delete");
    assert_eq!(events.last().unwrap().data()["id"], id);
    assert!(element_write::delete(&db, id, None)
        .await
        .unwrap()
        .is_none());
}

/// Element tags (`TAGS`): from import and writes, without surrounding spaces,
/// empty ones or repeats; a change without `TAGS` leaves them; `GetList` returns a string.
#[tokio::test]
async fn element_tags_are_normalized_and_kept() {
    let db = site().await;
    let row = elements::by_id(&db, 102).await.unwrap().unwrap();
    assert_eq!(row.tags.as_deref(), Some("office, company"));

    let input = fields(json!({
        "IBLOCK_ID": 3, "NAME": "With tags", "CODE": "s-tegami", "PREVIEW_TEXT": "Preview",
        "PROPERTY_VALUES": {"SOURCE": "Editorial team"}, "TAGS": " <b>City</b>,, deals ,deals",
    }));
    let prepared = prepare(&db, None, input.clone().into()).await;
    let id = element_write::save(&db, &prepared, &input, &SiteDirs::default(), None)
        .await
        .unwrap();
    let tags = |row: elements::ElementRow| row.tags;
    let row = elements::by_id(&db, id).await.unwrap().unwrap();
    assert_eq!(tags(row).as_deref(), Some("<b>City</b>, deals"));

    let change = fields(json!({"SORT": 10}));
    let prepared = prepare(&db, Some(id), change.clone().into()).await;
    element_write::save(&db, &prepared, &change, &SiteDirs::default(), None)
        .await
        .unwrap();
    let row = elements::by_id(&db, id).await.unwrap().unwrap();
    assert_eq!(tags(row).as_deref(), Some("<b>City</b>, deals"));

    let list = bystrex_db::getlist::list(
        &db,
        &bystrex_db::getlist::ListParams {
            filter: fields(json!({"ID": id})),
            select: vec!["ID".into(), "TAGS".into()],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(list.rows[0]["TAGS"], "<b>City</b>, deals");

    // A string that is too long is cut at whole tags.
    let long = (0..200)
        .map(|i| format!("t{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let change = fields(json!({ "TAGS": long }));
    let prepared = prepare(&db, Some(id), change.clone().into()).await;
    element_write::save(&db, &prepared, &change, &SiteDirs::default(), None)
        .await
        .unwrap();
    let kept = tags(elements::by_id(&db, id).await.unwrap().unwrap()).unwrap();
    assert!(kept.chars().count() <= 255 && kept.ends_with(|c: char| c.is_ascii_digit()));

    let change = fields(json!({"TAGS": " , "}));
    let prepared = prepare(&db, Some(id), change.clone().into()).await;
    element_write::save(&db, &prepared, &change, &SiteDirs::default(), None)
        .await
        .unwrap();
    assert_eq!(tags(elements::by_id(&db, id).await.unwrap().unwrap()), None);
}
