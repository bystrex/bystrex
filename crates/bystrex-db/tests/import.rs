#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Importing the `fixtures/migrate.json` fixture into an in-memory database.

use bystrex_core::sites::SiteDirs;
use std::path::PathBuf;

use bystrex_core::migrate::{Reader, Record};
use bystrex_core::schema::IblockSchema;
use bystrex_db::import::{self, Counts, ImportReport};
use bystrex_db::{elements, iblocks, paths, sections, Db};
use serde_json::json;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json")
}

/// Imports the fixture and applies its schema the same way the CLI does.
async fn import_fixture(db: &Db) -> ImportReport {
    let report = import::run(db, Reader::open(&fixture()).unwrap())
        .await
        .unwrap();
    let schemas: Vec<IblockSchema> = report
        .iblocks
        .iter()
        .map(|header| IblockSchema {
            header: header.clone(),
            properties: report
                .properties
                .iter()
                .filter(|p| p.iblock == header.code)
                .map(|p| p.property.clone())
                .collect(),
            landings: Vec::new(),
            file: String::new(),
        })
        .collect();
    let force: Vec<String> = schemas.iter().map(|s| s.code().to_owned()).collect();
    iblocks::sync(db, &schemas, &SiteDirs::default(), &force)
        .await
        .unwrap();
    report
}

#[tokio::test]
async fn imports_fixture_and_builds_urls() {
    let db = Db::memory().await.unwrap();
    let report = import_fixture(&db).await;

    assert_eq!(report.error_count, 0, "{:?}", report.errors);
    assert_eq!(
        report.counts["iblock"],
        Counts {
            created: 2,
            updated: 0
        }
    );
    assert_eq!(
        report.counts["section"],
        Counts {
            created: 3,
            updated: 0
        }
    );
    assert_eq!(
        report.counts["element"],
        Counts {
            created: 6,
            updated: 0
        }
    );
    assert_eq!(
        report.counts["redirect"],
        Counts {
            created: 2,
            updated: 0
        }
    );
    assert_eq!(
        report.counts["media"],
        Counts {
            created: 1,
            updated: 0
        }
    );
    assert!(!report.skipped.contains_key("media"));
    assert_eq!(report.pages.len(), 2);

    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    let element = elements::by_url(&db, "/news/company/2026/otkrytie-novogo-ofisa/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(element.name, "New office opening");
    assert_eq!(element.props_map()["TAGS"][0], "office");

    let section = sections::by_url(&db, "/news/company/2026/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(section.code_path, "company/2026");
    let chain = sections::chain(&db, section.id).await.unwrap();
    let names: Vec<&str> = chain.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Company news", "Year 2026"]);

    // A section returns elements of subsections; inactive elements are not visible.
    let company = sections::by_url(&db, "/news/company/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        elements::count(&db, news.id, Some(company.id))
            .await
            .unwrap(),
        2
    );
    assert_eq!(elements::count(&db, news.id, None).await.unwrap(), 3);
    assert!(elements::by_url(&db, "/news/chernovik/")
        .await
        .unwrap()
        .is_none());

    // An element without a section: no double slash in the address.
    let service = elements::by_url(&db, "/services/audit-sayta/")
        .await
        .unwrap();
    assert!(service.is_some());
}

#[tokio::test]
async fn repeated_import_creates_no_duplicates() {
    let db = Db::memory().await.unwrap();
    import_fixture(&db).await;
    let report = import_fixture(&db).await;

    assert_eq!(
        report.counts["section"],
        Counts {
            created: 0,
            updated: 3
        }
    );
    assert_eq!(
        report.counts["element"],
        Counts {
            created: 0,
            updated: 6
        }
    );
    assert_eq!(
        report.counts["redirect"],
        Counts {
            created: 0,
            updated: 2
        }
    );
    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    assert_eq!(elements::count(&db, news.id, None).await.unwrap(), 3);
    assert_eq!(iblocks::list(&db).await.unwrap().len(), 2);
}

#[tokio::test]
async fn resolves_legacy_paths_and_redirects() {
    let db = Db::memory().await.unwrap();
    import_fixture(&db).await;

    let target = paths::resolve_legacy(&db, "/новости/компания/2026/открытие-нового-офиса/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(target.kind, paths::KIND_ELEMENT);
    let element = elements::by_id(&db, target.entity_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(element.code, "otkrytie-novogo-ofisa");

    let target = paths::resolve_legacy(&db, "/новости/компания/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(target.kind, paths::KIND_SECTION);
    assert!(paths::resolve_legacy(&db, "/news/detail.php?ID=102")
        .await
        .unwrap()
        .is_some());
    assert!(paths::resolve_legacy(&db, "/нет/такого/")
        .await
        .unwrap()
        .is_none());

    assert_eq!(
        paths::find_redirect(&db, "/company.html").await.unwrap(),
        Some(("/about/".to_owned(), 301))
    );
    assert_eq!(
        paths::find_redirect(&db, "/old-news/company/")
            .await
            .unwrap(),
        Some(("/news/company/".to_owned(), 301))
    );
    assert_eq!(paths::find_redirect(&db, "/news/").await.unwrap(), None);
}

#[tokio::test]
async fn changed_mask_rebuilds_urls() {
    let db = Db::memory().await.unwrap();
    let report = import_fixture(&db).await;
    let mut header = report
        .iblocks
        .iter()
        .find(|h| h.code == "services")
        .unwrap()
        .clone();
    header.url_element = Some("#SITE_DIR#/uslugi/#ELEMENT_ID#/".to_owned());
    let schema = IblockSchema {
        header,
        properties: Vec::new(),
        landings: Vec::new(),
        file: String::new(),
    };
    iblocks::sync(&db, &[schema], &SiteDirs::single("/site"), &[])
        .await
        .unwrap();

    assert!(elements::by_url(&db, "/services/audit-sayta/")
        .await
        .unwrap()
        .is_none());
    let row = sqlx_free_lookup(&db).await;
    assert_eq!(
        row.url.as_deref(),
        Some(format!("/site/uslugi/{}/", row.id).as_str())
    );
}

async fn sqlx_free_lookup(db: &Db) -> elements::ElementRow {
    let services = iblocks::by_code(db, "services").await.unwrap().unwrap();
    elements::list(db, services.id, None, 1, 0)
        .await
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn file_database_uses_wal_and_two_pools() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("data/bystrex.db")).await.unwrap();
    import_fixture(&db).await;
    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    assert_eq!(elements::count(&db, news.id, None).await.unwrap(), 3);
    assert!(dir.path().join("data/bystrex.db-wal").exists());
    db.close().await;
}

/// Previous IDs are carried over as is; new records are numbered after them.
#[tokio::test]
async fn keeps_legacy_ids() {
    let db = Db::memory().await.unwrap();
    let report = import_fixture(&db).await;
    assert_eq!(report.error_count, 0, "{:?}", report.errors);

    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    assert_eq!(news.id, 3);
    let services = iblocks::by_code(&db, "services").await.unwrap().unwrap();
    assert_eq!(services.id, 7);
    let opening = elements::by_url(&db, "/news/company/2026/otkrytie-novogo-ofisa/")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((opening.id, opening.section_id), (102, Some(11)));
    // "srv-2" has no ID in the fixture: it comes next after the largest one.
    let ids: Vec<i64> = elements::list(&db, services.id, None, 10, 0)
        .await
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, [204, 205]);

    // A mask with `#ELEMENT_ID#` gives the previous address.
    let mut header = report.iblocks[1].clone();
    header.url_element = Some("#SITE_DIR#/services/detail.php?ID=#ELEMENT_ID#".to_owned());
    let schema = IblockSchema {
        header,
        properties: Vec::new(),
        landings: Vec::new(),
        file: String::new(),
    };
    iblocks::sync(
        &db,
        std::slice::from_ref(&schema),
        &SiteDirs::default(),
        &[],
    )
    .await
    .unwrap();
    assert!(elements::by_url(&db, "/services/detail.php?ID=204")
        .await
        .unwrap()
        .is_some());

    // A filled infoblock cannot get another ID: links to it would break.
    let mut moved = schema;
    moved.header.id = Some(70);
    let err = iblocks::sync(&db, &[moved], &SiteDirs::default(), &[])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("70"), "{err}");
}

#[tokio::test]
async fn reports_legacy_id_conflicts() {
    let db = Db::memory().await.unwrap();
    import_fixture(&db).await;
    let records = [
        // The ID is taken by another record.
        json!({"iblock": "news", "id": 102, "xml_id": "other", "code": "x", "name": "X"}),
        // The record is already in the database under another ID.
        json!({"iblock": "news", "id": 999, "xml_id": "e-2", "code": "itogi-goda", "name": "Results"}),
    ]
    .map(|v| Ok(Record::Element(serde_json::from_value(v).unwrap())));
    let report = import::run(&db, records.into_iter()).await.unwrap();
    assert_eq!(report.error_count, 2, "{:?}", report.errors);
    assert!(report.errors[0].contains("ID 102"), "{:?}", report.errors);
    assert!(report.errors[1].contains("85"), "{:?}", report.errors);
    assert_eq!(
        elements::by_id(&db, 102).await.unwrap().unwrap().code,
        "otkrytie-novogo-ofisa"
    );
}

#[tokio::test]
async fn hides_elements_outside_active_dates() {
    let db = Db::memory().await.unwrap();
    import_fixture(&db).await;
    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    let before = elements::count(&db, news.id, None).await.unwrap();
    let e1 = elements::by_id(&db, 102).await.unwrap().unwrap();
    let url = e1.url.clone().unwrap();
    assert!(elements::by_url(&db, &url).await.unwrap().is_some());

    // Activity has ended: the element disappears from the list and its address gives 404.
    sqlx::query("UPDATE elements SET active_to = '2020-01-01T00:00:00' WHERE id = 102")
        .execute(db.write())
        .await
        .unwrap();
    // The start has not come yet.
    sqlx::query("UPDATE elements SET active_from = '2999-01-01 00:00:00' WHERE id = 85")
        .execute(db.write())
        .await
        .unwrap();
    // An unrecognized date does not hide the element.
    sqlx::query("UPDATE elements SET active_to = 'someday' WHERE id = 97")
        .execute(db.write())
        .await
        .unwrap();
    assert_eq!(
        elements::count(&db, news.id, None).await.unwrap(),
        before - 2
    );
    let listed: Vec<i64> = elements::list(&db, news.id, None, 100, 0)
        .await
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    assert!(
        !listed.contains(&102) && !listed.contains(&85),
        "{listed:?}"
    );
    assert!(listed.contains(&97), "{listed:?}");
    assert!(elements::by_url(&db, &url).await.unwrap().is_none());
    // All active ones are exported for the index: dates are checked at query time.
    let all = elements::batch_after(&db, news.id, 0, 100).await.unwrap();
    assert!(all.iter().any(|e| e.id == 102 && e.active_to.is_some()));
}

#[tokio::test]
async fn compares_dates_in_site_time() {
    let db = Db::memory().await.unwrap();
    import_fixture(&db).await;
    let e1 = elements::by_id(&db, 102).await.unwrap().unwrap();
    let url = e1.url.clone().unwrap();
    // Activity ends in two hours UTC, that is, an hour ago in Moscow time.
    sqlx::query("UPDATE elements SET active_to = datetime('now', '+2 hours') WHERE id = 102")
        .execute(db.write())
        .await
        .unwrap();
    assert!(elements::by_url(&db, &url).await.unwrap().is_some());
    db.set_utc_offset(3 * 3600);
    assert!(elements::by_url(&db, &url).await.unwrap().is_none());
    let news = iblocks::by_code(&db, "news").await.unwrap().unwrap();
    let listed = elements::list(&db, news.id, None, 100, 0).await.unwrap();
    assert!(listed.iter().all(|e| e.id != 102));
    // A start "in two hours UTC" has already come in Moscow time.
    sqlx::query(
        "UPDATE elements SET active_to = NULL, active_from = datetime('now', '+2 hours') \
         WHERE id = 102",
    )
    .execute(db.write())
    .await
    .unwrap();
    assert!(elements::by_url(&db, &url).await.unwrap().is_some());
    db.set_utc_offset(0);
    assert!(elements::by_url(&db, &url).await.unwrap().is_none());
}
