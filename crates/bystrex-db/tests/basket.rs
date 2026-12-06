#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The basket on `fixtures/catalog.json`: prices of the base type and quantity
//! tiers, "Delay", guest merge on login, and refusals: foreign rows, a product
//! with offers, quantity and size limits.

use std::path::PathBuf;

use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::{self, basket, AddError};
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

fn units(n: i64) -> Fixed {
    Fixed(n * 10_000)
}

#[tokio::test]
async fn adds_sums_and_delays() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let blue = element(&db, "t-saw#blue").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();

    let row = basket::add(&db, me, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();
    // The same product again adds to the row.
    let again = basket::add(&db, me, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row, again);
    basket::add(&db, me, blue, units(1), "")
        .await
        .unwrap()
        .unwrap();

    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.currency, "RUB");
    assert_eq!(b.items.len(), 2);
    assert_eq!(b.items[0].quantity, units(2));
    assert_eq!(b.items[0].price, Some(499_000));
    assert_eq!(b.items[0].sum, Some(998_000));
    assert_eq!(b.total, 998_000 + 249_000);
    assert_eq!(b.count, 2);

    // A delayed row is not in the total.
    assert!(basket::set_delay(&db, me, row, true).await.unwrap());
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!((b.total, b.count), (249_000, 1));

    assert!(basket::set_quantity(&db, me, row, units(3)).await.unwrap());
    assert!(basket::set_delay(&db, me, row, false).await.unwrap());
    assert!(basket::remove(&db, me, b.items[1].id).await.unwrap());
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!((b.total, b.count), (3 * 499_000, 1));
}

#[tokio::test]
async fn price_follows_catalog() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    basket::add(&db, me, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE catalog_prices SET amount = 450000 WHERE element_id = ?1")
        .bind(drill)
        .execute(db.write())
        .await
        .unwrap();
    // A deactivated product stays in the basket without a price and out of the total.
    let b = basket::get(&db, me).await.unwrap();
    assert!(b.items[0].price.unwrap() <= 450_000);
    sqlx::query("UPDATE elements SET active = 0 WHERE id = ?1")
        .bind(drill)
        .execute(db.write())
        .await
        .unwrap();
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!((b.items[0].price, b.total, b.count), (None, 0, 0));
}

#[tokio::test]
async fn refuses_what_cannot_be_bought() {
    let db = db().await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    let saw = element(&db, "t-saw").await;
    let drill = element(&db, "t-drill").await;
    let add = |e, q| basket::add(&db, me, e, q, "");
    assert_eq!(add(saw, units(1)).await.unwrap(), Err(AddError::HasOffers));
    assert_eq!(
        add(999_999, units(1)).await.unwrap(),
        Err(AddError::NotFound)
    );
    assert_eq!(add(drill, Fixed(0)).await.unwrap(), Err(AddError::Quantity));
    assert_eq!(
        add(drill, units(-5)).await.unwrap(),
        Err(AddError::Quantity)
    );
    let huge = Fixed(basket::MAX_QUANTITY.0 + 1);
    assert_eq!(add(drill, huge).await.unwrap(), Err(AddError::Quantity));
    let props = "x".repeat(basket::MAX_PROPS + 1);
    assert_eq!(
        basket::add(&db, me, drill, units(1), &props).await.unwrap(),
        Err(AddError::Props)
    );
    // Repeated adds cannot push a row past the limit either.
    add(drill, basket::MAX_QUANTITY).await.unwrap().unwrap();
    assert_eq!(add(drill, units(1)).await.unwrap(), Err(AddError::Quantity));
}

#[tokio::test]
async fn basket_size_is_limited() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    for i in 0..basket::MAX_LINES {
        let props = format!("{{\"n\":{i}}}");
        basket::add(&db, me, drill, units(1), &props)
            .await
            .unwrap()
            .unwrap();
    }
    let more = basket::add(&db, me, drill, units(1), "{\"n\":\"last\"}").await;
    assert_eq!(more.unwrap(), Err(AddError::Full));
}

#[tokio::test]
async fn foreign_rows_are_untouchable() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let victim = basket::guest(&db, "hash-victim").await.unwrap();
    let attacker = basket::guest(&db, "hash-attacker").await.unwrap();
    let row = basket::add(&db, victim, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();

    // The attacker sends the victim's row id from a crafted form.
    assert!(!basket::set_quantity(&db, attacker, row, units(50))
        .await
        .unwrap());
    assert!(!basket::set_delay(&db, attacker, row, true).await.unwrap());
    assert!(!basket::remove(&db, attacker, row).await.unwrap());
    let b = basket::get(&db, victim).await.unwrap();
    assert_eq!(
        (b.items.len(), b.items[0].quantity, b.items[0].delay),
        (1, units(1), false)
    );
    assert!(basket::get(&db, attacker).await.unwrap().items.is_empty());
}

#[tokio::test]
async fn guest_basket_merges_on_login() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let blue = element(&db, "t-saw#blue").await;
    sqlx::query("INSERT INTO users (id, login, email) VALUES (7, 'buyer', 'buyer@example.test')")
        .execute(db.write())
        .await
        .unwrap();
    let account = basket::of_user(&db, 7).await.unwrap();
    assert_eq!(basket::of_user(&db, 7).await.unwrap(), account);
    basket::add(&db, account, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();

    let guest = basket::guest(&db, "hash-g").await.unwrap();
    basket::add(&db, guest, drill, units(2), "")
        .await
        .unwrap()
        .unwrap();
    basket::add(&db, guest, blue, units(1), "")
        .await
        .unwrap()
        .unwrap();

    // Guest 2 + account 1 of the same product → 3; the other row moves.
    basket::merge(&db, guest, account).await.unwrap();
    let b = basket::get(&db, account).await.unwrap();
    let q: Vec<_> = b.items.iter().map(|i| (i.element_id, i.quantity)).collect();
    assert_eq!(q, [(drill, units(3)), (blue, units(1))]);
    // The guest owner is gone: the old cookie starts an empty basket.
    let fresh = basket::guest(&db, "hash-g").await.unwrap();
    assert_ne!(fresh, guest);
    assert!(basket::get(&db, fresh).await.unwrap().items.is_empty());
}

#[tokio::test]
async fn stale_guest_baskets_are_purged() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let old = basket::guest(&db, "hash-old").await.unwrap();
    let new = basket::guest(&db, "hash-new").await.unwrap();
    basket::add(&db, old, drill, units(1), "")
        .await
        .unwrap()
        .unwrap();
    sqlx::query("UPDATE sale_fusers SET updated_at = datetime('now', '-31 days') WHERE id = ?1")
        .bind(old)
        .execute(db.write())
        .await
        .unwrap();
    assert_eq!(basket::purge_guests(&db).await.unwrap(), 1);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sale_basket")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(basket::get(&db, new).await.unwrap().items.is_empty());
}
