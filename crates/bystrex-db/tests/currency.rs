#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Catalog currencies: rates by date, refusals when adding a rate,
//! conversion in minor units and price format.

use bystrex_core::money::Fixed;
use bystrex_db::catalog::{self, currency};
use bystrex_db::Db;

async fn db() -> Db {
    let db = Db::memory().await.unwrap();
    catalog::ensure(&db).await.unwrap();
    for code in ["USD", "CNY", "JPY"] {
        let digits = if code == "JPY" { 0 } else { 2 };
        sqlx::query("INSERT INTO catalog_currencies (code, digits, rate_e4) VALUES (?1, ?2, 0)")
            .bind(code)
            .bind(digits)
            .execute(db.write())
            .await
            .unwrap();
    }
    db
}

#[tokio::test]
async fn rates_by_date_and_conversion() {
    let db = db().await;
    assert_eq!(currency::base(&db).await.unwrap().as_deref(), Some("RUB"));
    // Without a rate the conversion refuses instead of treating a dollar as a ruble.
    assert_eq!(
        currency::convert(&db, 100, "USD", "RUB", "2026-11-25")
            .await
            .unwrap(),
        None
    );
    currency::add_rate(&db, "USD", "2026-11-01", 1, "90.50")
        .await
        .unwrap()
        .unwrap();
    currency::add_rate(&db, "USD", "2026-11-20", 1, "100")
        .await
        .unwrap()
        .unwrap();
    currency::add_rate(&db, "CNY", "2026-11-01", 10, "125.00")
        .await
        .unwrap()
        .unwrap();
    // 100 USD → 724 CNY at the November 10 rates.
    let cny = currency::convert(&db, 10_000, "USD", "CNY", "2026-11-10")
        .await
        .unwrap();
    assert_eq!(cny, Some(72_400));
    // The rate for a date is the latest one not after it.
    let rub = |date: &'static str| {
        let db = db.clone();
        async move {
            currency::convert(&db, 100, "USD", "RUB", date)
                .await
                .unwrap()
        }
    };
    assert_eq!(rub("2026-11-19").await, Some(9_050));
    assert_eq!(rub("2026-11-20").await, Some(10_000));
    assert_eq!(
        rub("2026-10-01").await,
        None,
        "before the first rate, the default rate applies, and there is none"
    );
    assert_eq!(
        currency::convert(&db, 5, "RUB", "RUB", "").await.unwrap(),
        Some(5)
    );
    assert_eq!(
        currency::convert(&db, 5, "RUB", "XXX", "2026-11-25")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn bad_rates_are_refused() {
    let db = db().await;
    for (code, date, nominal, rate, why) in [
        (
            "RUB",
            "2026-11-01",
            1,
            "1",
            "Cannot create a rate for the base currency",
        ),
        ("USD", "", 1, "90", "No date specified"),
        ("USD", "01.11.2026", 1, "90", "Invalid date format"),
        ("USD", "2026-02-30", 1, "90", "Invalid date format"),
        ("USD", "2026-11-01", 0, "90", "Invalid nominal"),
        ("USD", "2026-11-01", 1, "", "No rate set"),
        ("USD", "2026-11-01", 1, "-5", "Invalid rate"),
        ("USD", "2026-11-01", 1, "1e9", "Invalid rate"),
        ("ZZZ", "2026-11-01", 1, "90", "No currency specified"),
    ] {
        let got = currency::add_rate(&db, code, date, nominal, rate)
            .await
            .unwrap();
        assert_eq!(got, Err(why.to_owned()), "{code} {date} {rate}");
    }
    currency::add_rate(&db, "USD", "2026-11-01", 1, "90")
        .await
        .unwrap()
        .unwrap();
    let again = currency::add_rate(&db, "USD", "2026-11-01", 1, "91")
        .await
        .unwrap();
    assert_eq!(
        again,
        Err("Perhaps a rate is already set for this date.".to_owned())
    );
}

#[tokio::test]
async fn base_currency_and_formats() {
    let db = db().await;
    assert_eq!(
        currency::format_price(&db, 345_670, "RUB").await.unwrap(),
        "3 456,70 ₽"
    );
    assert_eq!(
        currency::format_price(&db, 123_450, "USD").await.unwrap(),
        "$1,234.50"
    );
    assert_eq!(
        currency::format_price(&db, 1_500, "JPY").await.unwrap(),
        "1 500.00 JPY"
    );
    assert_eq!(currency::format_price(&db, 1, "XXX").await.unwrap(), "");

    assert!(currency::set_base(&db, "XXX").await.unwrap().is_err());
    // Without a default rate there is nothing to convert to the dollar with.
    let refused = currency::set_base(&db, "USD").await.unwrap().unwrap_err();
    assert!(refused.contains("no default rate"), "{refused}");
    sqlx::query("UPDATE catalog_currencies SET rate_e4 = 905000 WHERE code = 'USD'")
        .execute(db.write())
        .await
        .unwrap();
    currency::set_base(&db, "USD").await.unwrap().unwrap();
    assert_eq!(currency::base(&db).await.unwrap().as_deref(), Some("USD"));
    let bases: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM catalog_currencies WHERE is_base = 1")
            .fetch_one(db.read())
            .await
            .unwrap();
    assert_eq!(bases, 1);
    assert!(
        currency::valid_code("USD")
            && !currency::valid_code("usd")
            && !currency::valid_code("RUBL")
    );
}

#[tokio::test]
async fn api_dates_and_factor() {
    let db = db().await;
    currency::add_rate(&db, "USD", "2026-11-01", 1, "90.50")
        .await
        .unwrap()
        .unwrap();
    currency::add_rate(&db, "CNY", "2026-11-01", 10, "125.00")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        currency::rate_date(&db, "05.11.2026").await.unwrap(),
        "2026-11-05"
    );
    assert_eq!(
        currency::rate_date(&db, "2026-11-05 10:00:00")
            .await
            .unwrap(),
        "2026-11-05"
    );
    let today = currency::rate_date(&db, "").await.unwrap();
    for odd in ["1900-01-01", "2040-01-01", "31.02.2026", "garbage"] {
        assert_eq!(currency::rate_date(&db, odd).await.unwrap(), today, "{odd}");
    }
    let f = currency::factor(&db, "USD", "CNY", "2026-11-05")
        .await
        .unwrap();
    assert_eq!(f.as_deref(), Some("7.24"));
    let f = currency::factor(&db, "RUB", "USD", "2026-11-05")
        .await
        .unwrap();
    assert_eq!(f.as_deref(), Some("0.0110497238"));
    assert_eq!(
        currency::factor(&db, "JPY", "RUB", "2026-11-05")
            .await
            .unwrap(),
        None
    );
    let sum = currency::convert_fixed(
        &db,
        Fixed::parse("100").unwrap(),
        "USD",
        "CNY",
        "2026-11-05",
    );
    assert_eq!(sum.await.unwrap(), Fixed::parse("724"));
}

#[tokio::test]
async fn base_change_rebases_rates() {
    let db = db().await;
    for (code, nominal, rate) in [("USD", 1, 905_000), ("CNY", 10, 1_250_000)] {
        sqlx::query("UPDATE catalog_currencies SET nominal = ?1, rate_e4 = ?2 WHERE code = ?3")
            .bind(nominal)
            .bind(rate)
            .bind(code)
            .execute(db.write())
            .await
            .unwrap();
    }
    // Rate to the ruble on a date: 1 USD = 92.10 ₽.
    currency::add_rate(&db, "USD", "2026-11-01", 1, "92.10")
        .await
        .unwrap()
        .unwrap();
    let day = "2026-11-05";
    assert_eq!(
        currency::convert(&db, 10_000, "USD", "RUB", day)
            .await
            .unwrap(),
        Some(921_000)
    );

    currency::set_base(&db, "USD").await.unwrap().unwrap();
    let rub = currency::get(&db, "RUB").await.unwrap().unwrap();
    assert_eq!(
        (rub.nominal, rub.rate_e4, rub.is_base),
        (100, 11_050, false)
    );
    let cny = currency::get(&db, "CNY").await.unwrap().unwrap();
    assert_eq!((cny.nominal, cny.rate_e4), (10, 13_812));
    // The ruble rate for the date no longer applies: the dollar is now the base itself,
    // and the ruble uses the default rate recomputed to the dollar.
    let usd = currency::get(&db, "USD").await.unwrap().unwrap();
    assert!(usd.is_base && usd.nominal == 1 && usd.rate_e4 == 10_000);
    assert_eq!(
        currency::convert(&db, 100_000, "RUB", "USD", day)
            .await
            .unwrap(),
        Some(1_105)
    );
    assert_eq!(
        currency::convert(&db, 10_000, "USD", "CNY", day)
            .await
            .unwrap(),
        Some(72_401)
    );

    // A new rate on the same date is now to the dollar, with no conflict with the old one.
    currency::add_rate(&db, "RUB", "2026-11-01", 100, "1.0858")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        currency::convert(&db, 100_000, "RUB", "USD", day)
            .await
            .unwrap(),
        Some(1_086)
    );
    let usd_rate = currency::add_rate(&db, "USD", "2026-11-02", 1, "1")
        .await
        .unwrap();
    assert_eq!(
        usd_rate.unwrap_err(),
        "Cannot create a rate for the base currency"
    );

    // Back to the ruble: the ruble-to-dollar rate disappears, the rate to the ruble is in effect again.
    currency::set_base(&db, "RUB").await.unwrap().unwrap();
    assert_eq!(
        currency::convert(&db, 10_000, "USD", "RUB", day)
            .await
            .unwrap(),
        Some(921_000)
    );
}
