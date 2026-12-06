#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Basket rules and coupons on `fixtures/catalog.json`: a rule from a basket
//! sum, a coupon rule, a coupon for one row, use limits, the order keeps the
//! discounted price; refusals: unknown, used up and inactive codes.

use std::path::PathBuf;

use bystrex_core::migrate::Reader;
use bystrex_core::money::discount::PERCENT;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::coupon::{self, Status};
use bystrex_db::sale::discount::{self, Discount};
use bystrex_db::sale::{self, basket, order, Buyer};
use bystrex_db::Db;

async fn db() -> Db {
    let db = Db::memory().await.unwrap();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/catalog.json");
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    import::run_with(&db, Reader::open(&path).unwrap(), opts)
        .await
        .unwrap();
    sale::ensure(&db).await.unwrap();
    db
}

async fn element(db: &Db, xml_id: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_one(db.read())
        .await
        .unwrap()
}

fn rule(action: &str, value: i64) -> Discount {
    Discount {
        id: 0,
        name: "test".into(),
        active: true,
        priority: 1,
        sort: 100,
        last: false,
        action: action.into(),
        value,
        to_zero: false,
        max_unit: None,
        min_total: None,
        active_from: None,
        active_to: None,
        coupon_only: false,
    }
}

#[tokio::test]
async fn rules_and_coupons_change_basket_prices() {
    let db = db().await;
    let drill = element(&db, "t-drill").await; // 4 990.00
    let blue = element(&db, "t-saw#blue").await; // 2 490.00
    let me = basket::guest(&db, "hash-a").await.unwrap();
    basket::add(&db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    basket::add(&db, me, blue, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();

    // 10% from a basket of 8 000.
    let big = Discount {
        min_total: Some(800_000),
        ..rule("percent", 10 * PERCENT)
    };
    discount::add(&db, &big).await.unwrap();
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.total, 748_000, "below the threshold, no discount");
    basket::add(&db, me, blue, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.items[0].base_price, Some(499_000));
    assert_eq!(b.items[0].price, Some(449_100));
    assert_eq!(b.total, 449_100 + 2 * 224_100);

    // A coupon for one row: 500 off the first row only.
    let promo = Discount {
        coupon_only: true,
        ..rule("per_unit", 50_000)
    };
    let promo = discount::add(&db, &promo).await.unwrap();
    discount::add_coupon(&db, promo, "SL-TEST1-AAAAAAA", "position", Some(1))
        .await
        .unwrap();
    assert_eq!(
        coupon::enter(&db, me, " sl-test1-aaaaaaa ").await.unwrap(),
        Status::Added
    );
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.applied, ["SL-TEST1-AAAAAAA"]);
    assert_eq!(b.items[0].price, Some(399_100));
    assert_eq!(b.items[1].price, Some(224_100));

    // The order keeps the discounted price and uses the coupon up.
    let buyer = Buyer {
        name: "B".into(),
        email: "b@example.test".into(),
        ..Buyer::default()
    };
    let id = order::place(&db, me, None, &buyer).await.unwrap().unwrap();
    let o = order::of_owner(&db, me, id).await.unwrap().unwrap();
    assert_eq!(o.price, 399_100 + 2 * 224_100);
    assert!(basket::get(&db, me).await.unwrap().coupons.is_empty());
    let other = basket::guest(&db, "hash-b").await.unwrap();
    assert_eq!(
        coupon::enter(&db, other, "SL-TEST1-AAAAAAA").await.unwrap(),
        Status::Unusable
    );
}

#[tokio::test]
async fn coupon_refusals() {
    let db = db().await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    for code in [
        "NOPE",
        "",
        "x".repeat(coupon::MAX_LEN + 1).as_str(),
        "' OR 1=1 --",
    ] {
        assert_eq!(
            coupon::enter(&db, me, code).await.unwrap(),
            Status::NotFound,
            "{code}"
        );
    }
    let off = Discount {
        active: false,
        coupon_only: true,
        ..rule("percent", PERCENT)
    };
    let off = discount::add(&db, &off).await.unwrap();
    discount::add_coupon(&db, off, "OFFRULE", "multi", None)
        .await
        .unwrap();
    assert_eq!(
        coupon::enter(&db, me, "OFFRULE").await.unwrap(),
        Status::Unusable
    );
    let old = Discount {
        active_to: Some("2000-01-01 00:00:00".into()),
        coupon_only: true,
        ..rule("percent", PERCENT)
    };
    let old = discount::add(&db, &old).await.unwrap();
    discount::add_coupon(&db, old, "EXPIRED", "multi", None)
        .await
        .unwrap();
    assert_eq!(
        coupon::enter(&db, me, "EXPIRED").await.unwrap(),
        Status::Unusable
    );
    assert!(discount::add(&db, &rule("free", 1)).await.is_err());

    let ok = discount::add(
        &db,
        &Discount {
            coupon_only: true,
            ..rule("percent", PERCENT)
        },
    )
    .await
    .unwrap();
    for n in 0..coupon::MAX_PER_BASKET {
        discount::add_coupon(&db, ok, &format!("MANY{n}"), "multi", None)
            .await
            .unwrap();
        assert_eq!(
            coupon::enter(&db, me, &format!("MANY{n}")).await.unwrap(),
            Status::Added
        );
    }
    discount::add_coupon(&db, ok, "ONEMORE", "multi", None)
        .await
        .unwrap();
    assert_eq!(
        coupon::enter(&db, me, "ONEMORE").await.unwrap(),
        Status::TooMany
    );
    assert!(coupon::remove(&db, me, "many0").await.unwrap());
}

#[test]
fn generated_codes_have_the_bitrix_shape() {
    for _ in 0..50 {
        let code = coupon::generate().unwrap();
        let parts: Vec<&str> = code.split('-').collect();
        assert_eq!(parts.len(), 3, "{code}");
        assert_eq!((parts[0], parts[1].len(), parts[2].len()), ("SL", 5, 7));
        assert!(code[3..]
            .chars()
            .all(|c| c == '-' || c.is_ascii_uppercase() || c.is_ascii_digit()));
    }
}

#[tokio::test]
async fn final_price_is_rounded_by_price_type_rules() {
    use bystrex_core::money::rounding::{Method, RoundingRule};
    use bystrex_db::catalog::rounding;
    let db = db().await;
    let drill = element(&db, "t-drill").await; // 4 990.00
    let me = basket::guest(&db, "hash-a").await.unwrap();
    basket::add(&db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    discount::add(&db, &rule("percent", 7 * PERCENT))
        .await
        .unwrap();
    // 4 990 − 7% = 4 640.70 without rules.
    assert_eq!(
        basket::get(&db, me).await.unwrap().items[0].price,
        Some(464_070)
    );

    let base: i64 = sqlx::query_scalar(
        "SELECT id FROM catalog_price_types ORDER BY is_base DESC, sort, id LIMIT 1",
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    let up10 = RoundingRule {
        price_from: 0,
        method: Method::Up,
        precision: Fixed(100_000),
    };
    rounding::set_rules(&db, base, &[up10])
        .await
        .unwrap()
        .unwrap();
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.items[0].price, Some(465_000));
    assert_eq!(b.items[0].base_price, Some(499_000));
    assert_eq!(b.total, 465_000);

    // Refused rules leave the old ones.
    let odd = RoundingRule {
        precision: Fixed(30_000),
        ..up10
    };
    assert!(rounding::set_rules(&db, base, &[odd])
        .await
        .unwrap()
        .is_err());
    assert!(rounding::set_rules(&db, base, &[up10, up10])
        .await
        .unwrap()
        .is_err());
    assert_eq!(rounding::rules_of(&db, base).await.unwrap(), [up10]);
}
