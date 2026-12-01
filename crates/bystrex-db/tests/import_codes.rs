#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Codes in the 1C exchange: the database picks a free code, and a product's address
//! does not depend on the order of products in the export.

use bystrex_core::migrate::Record;
use bystrex_db::import::{self, Options};
use bystrex_db::Db;
use serde_json::{json, Value};

const EXCHANGE: Options = Options {
    catalog: false,
    exchange_codes: true,
};

fn element(xml_id: &str, name: &str, code: &str) -> Value {
    json!({"kind": "element", "iblock": "catalog", "xml_id": xml_id, "code": code, "name": name})
}

async fn run(db: &Db, records: Vec<Value>, options: Options) {
    let mut all = vec![json!({"kind": "iblock", "code": "catalog", "name": "Catalog"})];
    all.extend(records);
    let report = import::run_with(db, all.into_iter().map(Record::from_value), options)
        .await
        .unwrap();
    assert_eq!(report.errors, Vec::<String>::new());
}

async fn code(db: &Db, xml_id: &str) -> String {
    sqlx::query_scalar("SELECT code FROM elements WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(db.read())
        .await
        .unwrap()
}

#[tokio::test]
async fn same_names_keep_their_codes_in_any_order() {
    let db = Db::memory().await.unwrap();
    let a = element("a", "Jigsaw", "lobzik");
    let b = element("b", "Jigsaw", "lobzik");
    run(&db, vec![a.clone(), b.clone()], EXCHANGE).await;
    assert_eq!(
        (code(&db, "a").await, code(&db, "b").await),
        ("lobzik".into(), "lobzik_1".into())
    );

    // The next export in a different order: addresses do not swap.
    run(&db, vec![b, a], EXCHANGE).await;
    assert_eq!(
        (code(&db, "a").await, code(&db, "b").await),
        ("lobzik".into(), "lobzik_1".into())
    );

    // A third identical one gets the next free number.
    run(&db, vec![element("c", "Jigsaw", "lobzik")], EXCHANGE).await;
    assert_eq!(code(&db, "c").await, "lobzik_2");
}

#[tokio::test]
async fn renamed_product_gets_new_code_and_site_codes_are_not_taken() {
    let db = Db::memory().await.unwrap();
    // A product created on the site and a product from 1C with the same name.
    run(
        &db,
        vec![element("site-1", "Drill", "drel")],
        Options::default(),
    )
    .await;
    run(&db, vec![element("t-1", "Drill", "drel")], EXCHANGE).await;
    assert_eq!(code(&db, "site-1").await, "drel");
    assert_eq!(code(&db, "t-1").await, "drel_1");

    // A renamed product gets a new code; a refined name with the same
    // code prefix does not change the code.
    run(
        &db,
        vec![element("t-1", "Screwdriver", "shurupovert")],
        EXCHANGE,
    )
    .await;
    assert_eq!(code(&db, "t-1").await, "shurupovert");
    run(&db, vec![element("t-1", "Screw", "shurup")], EXCHANGE).await;
    assert_eq!(code(&db, "t-1").await, "shurupovert");

    // Outside exchange mode the record's code is taken as is.
    run(
        &db,
        vec![element("t-1", "Screw", "shurup")],
        Options::default(),
    )
    .await;
    assert_eq!(code(&db, "t-1").await, "shurup");
}

#[tokio::test]
async fn many_same_names_do_not_scan_one_by_one() {
    let db = Db::memory().await.unwrap();
    let records = (0..300)
        .map(|n| element(&format!("x{n}"), "Bolt", "bolt"))
        .collect();
    run(&db, records, EXCHANGE).await;
    let distinct: i64 = sqlx::query_scalar("SELECT COUNT(DISTINCT code) FROM elements")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(distinct, 300);
    assert_eq!(code(&db, "x299").await, "bolt_299");
}
