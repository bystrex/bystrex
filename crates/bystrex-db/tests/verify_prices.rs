#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `migrate verify --export` prices: right after the import every price of
//! `fixtures/catalog.json` matches; a changed amount, a changed currency and a
//! missing price are each reported with the expected and the actual value.

use std::path::PathBuf;

use bystrex_core::migrate::Reader;
use bystrex_db::catalog::verify_prices::check;
use bystrex_db::import::{self, Options};
use bystrex_db::Db;

fn export() -> Reader {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/catalog.json");
    Reader::open(&path).unwrap()
}

async fn exec(db: &Db, sql: &'static str) {
    sqlx::query(sql).execute(db.write()).await.unwrap();
}

#[tokio::test]
async fn changed_and_missing_prices_are_found() {
    let db = Db::memory().await.unwrap();
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    import::run_with(&db, export(), opts).await.unwrap();

    let clean = check(&db, export()).await.unwrap();
    assert_eq!(
        (clean.checked, clean.differing),
        (5, 0),
        "{:?}",
        clean.diffs
    );

    exec(
        &db,
        "UPDATE catalog_prices SET amount = 499100 WHERE element_id = (SELECT id FROM elements WHERE xml_id = 't-drill') AND price_type_id = (SELECT id FROM catalog_price_types WHERE xml_id = 'pt-retail')",
    )
    .await;
    exec(
        &db,
        "UPDATE catalog_prices SET currency = 'EUR'
         WHERE element_id = (SELECT id FROM elements WHERE xml_id = 't-saw#red')",
    )
    .await;
    exec(
        &db,
        "DELETE FROM catalog_prices WHERE element_id = (SELECT id FROM elements WHERE xml_id = 't-drill') AND quantity_from = 10",
    )
    .await;

    let r = check(&db, export()).await.unwrap();
    assert_eq!((r.checked, r.differing), (5, 3), "{:?}", r.diffs);
    let drill_retail = r
        .diffs
        .iter()
        .find(|d| d.xml_id == "t-drill" && d.price_type == "pt-retail")
        .unwrap();
    assert_eq!(drill_retail.expected, "4990.00 RUB");
    assert_eq!(drill_retail.actual.as_deref(), Some("4991.00 RUB"));
    let red = r.diffs.iter().find(|d| d.xml_id == "t-saw#red").unwrap();
    assert_eq!(red.actual.as_deref(), Some("29.99 EUR"));
    let gone = r
        .diffs
        .iter()
        .find(|d| d.xml_id == "t-drill" && d.quantity_from == 10)
        .unwrap();
    assert_eq!(
        (gone.expected.as_str(), gone.actual.as_deref()),
        ("4300.00 RUB", None)
    );
}
