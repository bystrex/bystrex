#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Settings → Currencies": currency, format, rates by date, permissions and refusals.

mod common;

use axum::http::StatusCode;
use bystrex_db::catalog::currency;
use bystrex_db::groups;
use common::{enc, TestSite};

const LIST: &str = "/bitrix/admin/currencies.php?lang=ru";
const EDIT: &str = "/bitrix/admin/currency_edit.php?lang=ru";
const RATES: &str = "/bitrix/admin/currencies_rates.php?lang=ru";
const RATE: &str = "/bitrix/admin/currency_rate_edit.php?lang=ru";

async fn catalog_site() -> TestSite {
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replacen("catalog = false", "catalog = true", 1),
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site.user("admin", &[1]).await;
    site
}

#[tokio::test]
async fn admin_adds_currency_rate_and_format() {
    let site = catalog_site().await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(
        desk.body.contains("currencies.php"),
        "\"Currencies\" menu item"
    );

    admin.get(EDIT).await;
    let form = format!(
        "CURRENCY=usd&DIGITS=2&AMOUNT_CNT=1&AMOUNT=90.50&SORT=200&FORMAT_STRING={}&DEC_POINT=.&THOUSANDS_SEP={}&save=Y",
        enc("$#"),
        enc(",")
    );
    let saved = admin.submit(EDIT, &form).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let usd = currency::get(&site.db, "USD").await.unwrap().unwrap();
    assert_eq!((usd.nominal, usd.rate_e4, usd.sort), (1, 905_000, 200));

    // A duplicate code and garbage in fields are form errors, nothing is written.
    admin.get(EDIT).await;
    let again = admin
        .submit(
            EDIT,
            "CURRENCY=USD&DIGITS=9&AMOUNT_CNT=0&AMOUNT=abc&FORMAT_STRING=руб.&save=Y",
        )
        .await;
    assert_eq!(again.status, StatusCode::OK);
    for text in [
        "Currency USD already exists",
        "Digits in minor units",
        "Invalid nominal",
        "Invalid rate",
        "# sign",
    ] {
        assert!(again.body.contains(text), "{text}: {}", again.body);
    }

    let list = admin.get(LIST).await;
    assert!(list.body.contains("$1,234.50"), "{}", list.body);
    assert!(list.body.contains("90.5 per 1"), "{}", list.body);

    // A rate for a date: the date as DD.MM.YYYY, a repeat for the same date is refused.
    admin.get(RATE).await;
    let rate = "CURRENCY=USD&DATE_RATE=01.11.2026&RATE_CNT=1&RATE=92.10";
    let added = admin.submit(RATE, rate).await;
    assert_eq!(added.status, StatusCode::SEE_OTHER, "{}", added.body);
    let usd = currency::get(&site.db, "USD").await.unwrap().unwrap();
    let on = currency::rate_on(&site.db, &usd, "2026-11-05")
        .await
        .unwrap();
    assert_eq!(on.rate.0, 921_000);
    admin.get(RATE).await;
    let dup = admin.submit(RATE, rate).await;
    assert!(
        dup.body.contains("a rate is already set for this date"),
        "{}",
        dup.body
    );
    let base = admin
        .submit(RATE, "CURRENCY=RUB&DATE_RATE=01.11.2026&RATE_CNT=1&RATE=1")
        .await;
    assert!(base.body.contains("base currency"), "{}", base.body);
    let rates = admin.get(&format!("{RATES}&filter_currency=USD")).await;
    assert!(rates.body.contains("01.11.2026"), "{}", rates.body);

    let removed = admin
        .submit(RATES, "row_action=delete:USD:RUB:2026-11-01")
        .await;
    assert_eq!(removed.status, StatusCode::SEE_OTHER);
    let on = currency::rate_on(&site.db, &usd, "2026-11-05")
        .await
        .unwrap();
    assert_eq!(on.rate.0, 905_000, "after deletion, the default rate");
}

#[tokio::test]
async fn base_and_used_currency_are_not_deleted() {
    let site = catalog_site().await;
    currency::add(&site.db, "USD", 2).await.unwrap();
    let mut admin = site.login("admin").await;
    admin.get(LIST).await;
    let reply = admin.submit(LIST, "row_action=delete:RUB").await;
    assert!(
        reply.body.contains("The base currency cannot be deleted"),
        "{}",
        reply.body
    );
    assert!(currency::get(&site.db, "RUB").await.unwrap().is_some());

    // A currency without a rate does not become the base: rates to it cannot be recalculated.
    let reply = admin.submit(LIST, "row_action=base:USD").await;
    assert!(reply.body.contains("no default rate"), "{}", reply.body);
    assert_eq!(
        currency::base(&site.db).await.unwrap().as_deref(),
        Some("RUB")
    );

    let reply = admin.submit(LIST, "row_action=delete:USD").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(currency::get(&site.db, "USD").await.unwrap().is_none());
}

#[tokio::test]
async fn currency_pages_need_rights_token_and_catalog() {
    let site = catalog_site().await;
    // Without "Catalog" there is no section.
    let plain = TestSite::new().await;
    plain.user("admin", &[1]).await;
    let mut admin = plain.login("admin").await;
    assert_eq!(admin.get(LIST).await.status, StatusCode::NOT_FOUND);
    let desk = admin.get("/bitrix/admin/").await;
    assert!(!desk.body.contains("currencies.php"));

    // Without the form token the request is refused, no currency is created.
    let mut admin = site.login("admin").await;
    admin.get(EDIT).await;
    let forged = admin
        .post(EDIT, "CURRENCY=EUR&DIGITS=2&AMOUNT_CNT=1&AMOUNT=100&save=Y")
        .await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(currency::get(&site.db, "EUR").await.unwrap().is_none());

    // "Read" permission: the list is visible, changes are not allowed.
    let readers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Currencies: read".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(
        &site.db,
        readers,
        &[("main".into(), "R".into()), ("currency".into(), "R".into())],
    )
    .await
    .unwrap();
    site.user("reader", &[readers]).await;
    let mut reader = site.login("reader").await;
    let list = reader.get(LIST).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.body.contains("Add currency"));
    let edit = reader
        .submit(EDIT, "CURRENCY=EUR&DIGITS=2&AMOUNT_CNT=1&AMOUNT=100&save=Y")
        .await;
    assert_eq!(edit.status, StatusCode::FORBIDDEN);
    let base = reader.submit(LIST, "row_action=base:EUR").await;
    assert_eq!(base.status, StatusCode::FORBIDDEN);
    assert_eq!(reader.get(RATE).await.status, StatusCode::FORBIDDEN);
    assert!(currency::get(&site.db, "EUR").await.unwrap().is_none());

    // Without currency permission it is closed.
    site.user("nobody", &[]).await;
    let mut nobody = site.login_any("nobody").await;
    assert_eq!(nobody.get(LIST).await.status, StatusCode::FORBIDDEN);
}
