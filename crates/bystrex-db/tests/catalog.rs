#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The "Catalog" module: importing `fixtures/catalog.json`: price types, warehouses,
//! offers, prices in minor units, stock; a repeat without duplicates.

use std::path::PathBuf;

use bystrex_core::migrate::{Reader, Record};
use bystrex_core::money::Fixed;
use bystrex_db::catalog::{self, Price};
use bystrex_db::import::{self, Counts, Options};
use bystrex_db::Db;
use serde_json::json;

const ON: Options = Options {
    catalog: true,
    exchange_codes: false,
};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/catalog.json")
}

async fn element(db: &Db, xml_id: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(db.read())
        .await
        .unwrap()
}

async fn count(db: &Db, table: &str) -> i64 {
    // Table names are constants of this test.
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
        .fetch_one(db.read())
        .await
        .unwrap()
}

fn price(t: &str, from: i64, to: Option<i64>, amount: i64, cur: &str) -> Price {
    Price {
        price_type: t.into(),
        quantity_from: from,
        quantity_to: to,
        amount,
        currency: cur.into(),
    }
}

#[tokio::test]
async fn imports_prices_offers_and_stock() {
    let db = Db::memory().await.unwrap();
    let report = import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    assert_eq!(report.errors, Vec::<String>::new());
    assert_eq!(
        report.counts["price"],
        Counts {
            created: 5,
            updated: 0
        }
    );
    assert_eq!(
        report.counts["offer"],
        Counts {
            created: 2,
            updated: 0
        }
    );

    let drill = element(&db, "t-drill").await;
    assert_eq!(
        catalog::prices(&db, drill).await.unwrap(),
        [
            price("pt-retail", 0, None, 499_000, "RUB"),
            price("pt-opt", 0, Some(9), 450_050, "RUB"),
            price("pt-opt", 10, None, 430_000, "RUB"),
        ]
    );
    let product = catalog::product(&db, drill).await.unwrap().unwrap();
    assert_eq!(product.quantity, Fixed::parse("12").unwrap());
    let stores: Vec<_> = catalog::store_amounts(&db, drill)
        .await
        .unwrap()
        .into_iter()
        .map(|s| (s.store, s.quantity.to_string()))
        .collect();
    assert_eq!(
        stores,
        [
            ("s-main".to_owned(), "10".to_owned()),
            ("s-2".to_owned(), "2".to_owned())
        ]
    );

    let saw = element(&db, "t-saw").await;
    let offers = catalog::offers_of(&db, saw).await.unwrap();
    assert_eq!(
        offers,
        [
            element(&db, "t-saw#blue").await,
            element(&db, "t-saw#red").await
        ]
    );
    let blue = catalog::product(&db, offers[0]).await.unwrap().unwrap();
    assert_eq!(
        (blue.parent_id, blue.quantity.to_string()),
        (Some(saw), "0.5".to_owned())
    );
    assert_eq!(
        catalog::prices(&db, offers[0]).await.unwrap(),
        [price("pt-retail", 0, None, 249_000, "RUB")]
    );
    assert_eq!(
        catalog::prices(&db, offers[1]).await.unwrap(),
        [price("pt-retail", 0, None, 2_999, "USD")]
    );

    // The first price type became the base; the currency from the price appeared in the list.
    let base: String =
        sqlx::query_scalar("SELECT xml_id FROM catalog_price_types WHERE is_base = 1")
            .fetch_one(db.read())
            .await
            .unwrap();
    assert_eq!(base, "pt-retail");
    assert_eq!(count(&db, "catalog_currencies").await, 2);
    let link: Option<i64> = sqlx::query_scalar(
        "SELECT c.parent_iblock_id FROM catalog_iblocks c JOIN iblocks i ON i.id = c.iblock_id WHERE i.code = 'catalog_offers'",
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    assert!(
        link.is_some(),
        "the offers infoblock is linked to the catalog"
    );
}

#[tokio::test]
async fn reimport_has_no_duplicates() {
    let db = Db::memory().await.unwrap();
    import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    let tables = [
        "elements",
        "catalog_price_types",
        "catalog_stores",
        "catalog_products",
        "catalog_prices",
        "catalog_store_amounts",
    ];
    let mut before = Vec::new();
    for t in tables {
        before.push(count(&db, t).await);
    }
    let again = import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    assert_eq!(
        again.counts["price"],
        Counts {
            created: 0,
            updated: 5
        }
    );
    assert_eq!(
        again.counts["offer"],
        Counts {
            created: 0,
            updated: 2
        }
    );
    for (t, n) in tables.iter().zip(before) {
        assert_eq!(count(&db, t).await, n, "{t}");
    }
}

#[tokio::test]
async fn disabled_module_skips_catalog_records() {
    let db = Db::memory().await.unwrap();
    let report = import::run(&db, Reader::open(&fixture()).unwrap())
        .await
        .unwrap();
    assert_eq!(report.skipped["price (the catalog module is off)"], 5);
    assert_eq!(report.skipped["offer (the catalog module is off)"], 2);
    assert!(
        !catalog::installed(&db).await.unwrap(),
        "a disabled module creates no tables"
    );
}

async fn run(db: &Db, records: Vec<serde_json::Value>) -> Vec<String> {
    let records = records.into_iter().map(Record::from_value);
    import::run_with(db, records, ON).await.unwrap().errors
}

/// Hostile and erroneous records: refused with a reason, the database does not change.
#[tokio::test]
async fn bad_catalog_records_are_refused() {
    let db = Db::memory().await.unwrap();
    import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    let base = json!({"kind": "price", "iblock": "catalog", "xml_id": "t-drill", "price_type": "pt-retail"});
    let with = |extra: serde_json::Value| {
        let mut v = base.clone();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    };
    let errors = run(
        &db,
        vec![
            with(json!({"amount": "1", "currency": "RUB'; DROP TABLE elements;--"})),
            with(json!({"amount": "1", "currency": "rub"})),
            with(json!({"amount": "1e9", "currency": "RUB"})),
            with(json!({"amount": "-5", "currency": "RUB"})),
            with(json!({"amount": "99999999999999999999", "currency": "RUB"})),
            with(json!({"amount": "1", "currency": "RUB", "quantity_from": 10, "quantity_to": 2})),
            with(json!({"amount": "1", "currency": "RUB", "price_type": "no-such"})),
            with(json!({"amount": "1", "currency": "RUB", "xml_id": "no-such"})),
            json!({"kind": "offer", "iblock": "catalog", "product_iblock": "catalog", "product_xml_id": "t-saw",
                   "xml_id": "loop", "code": "loop", "name": "Product of itself"}),
            json!({"kind": "offer", "iblock": "catalog_offers", "product_iblock": "catalog", "product_xml_id": "no",
                   "xml_id": "orphan", "code": "orphan", "name": "Orphan"}),
            json!({"kind": "stock", "iblock": "catalog", "xml_id": "t-drill", "store": "no", "quantity": "1"}),
            json!({"kind": "stock", "iblock": "catalog", "xml_id": "t-drill", "quantity": "many"}),
            json!({"kind": "store", "xml_id": "", "name": "No code"}),
        ],
    )
    .await;
    assert_eq!(errors.len(), 13, "{errors:#?}");
    let drill = element(&db, "t-drill").await;
    assert_eq!(catalog::prices(&db, drill).await.unwrap().len(), 3);
    assert_eq!(count(&db, "elements").await, 4);
    assert_eq!(count(&db, "catalog_stores").await, 2);
}

#[tokio::test]
async fn reimport_replaces_price_set_of_each_product() {
    let db = Db::memory().await.unwrap();
    import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    // In the new export the drill has only one retail price left: the wholesale tiers
    // are removed and must not sell the product at the old price.
    let errors = run(
        &db,
        vec![
            json!({"kind": "price", "iblock": "catalog", "xml_id": "t-drill",
                    "price_type": "pt-retail", "amount": "5100", "currency": "RUB"}),
        ],
    )
    .await;
    assert_eq!(errors, Vec::<String>::new());
    let drill = element(&db, "t-drill").await;
    assert_eq!(
        catalog::prices(&db, drill).await.unwrap(),
        [price("pt-retail", 0, None, 510_000, "RUB")]
    );
    // Prices of products missing from the export are untouched.
    let red = element(&db, "t-saw#red").await;
    assert_eq!(
        catalog::prices(&db, red).await.unwrap(),
        [price("pt-retail", 0, None, 2_999, "USD")]
    );
}

#[tokio::test]
async fn repeated_offer_in_one_file_keeps_last_prices() {
    let db = Db::memory().await.unwrap();
    import::run_with(&db, Reader::open(&fixture()).unwrap(), ON)
        .await
        .unwrap();
    let drill_price = |amount: &str| {
        json!({"kind": "price", "iblock": "catalog", "xml_id": "t-drill",
               "price_type": "pt-retail", "amount": amount, "currency": "RUB"})
    };
    // The drill offer appeared twice, with another product in between:
    // the price set from the last one remains.
    let errors = run(
        &db,
        vec![
            drill_price("5100"),
            json!({"kind": "price", "iblock": "catalog_offers", "xml_id": "t-saw#red",
                    "price_type": "pt-retail", "amount": "30", "currency": "USD"}),
            drill_price("5200"),
        ],
    )
    .await;
    assert_eq!(errors, Vec::<String>::new());
    let drill = element(&db, "t-drill").await;
    assert_eq!(
        catalog::prices(&db, drill).await.unwrap(),
        [price("pt-retail", 0, None, 520_000, "RUB")]
    );
    let red = element(&db, "t-saw#red").await;
    assert_eq!(
        catalog::prices(&db, red).await.unwrap(),
        [price("pt-retail", 0, None, 3_000, "USD")]
    );
}
