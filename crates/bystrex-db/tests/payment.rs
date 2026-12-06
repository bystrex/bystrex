#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Payment rows: an attempt is only for an unpaid, live order; a confirmed
//! status marks the order paid only for the full amount in its currency, once.

use std::path::PathBuf;

use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::payment::{self, Settled};
use bystrex_db::sale::{self, basket, order, order_admin, Buyer};
use bystrex_db::Db;

async fn placed() -> (Db, i64) {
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
    let drill: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = 't-drill'")
        .fetch_one(db.read())
        .await
        .unwrap();
    let me = basket::guest(&db, "hash-a").await.unwrap();
    basket::add(&db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let buyer = Buyer {
        name: "Test".into(),
        email: "buyer@example.test".into(),
        ..Buyer::default()
    };
    let id = order::place(&db, me, None, &buyer).await.unwrap().unwrap();
    (db, id)
}

#[tokio::test]
async fn only_the_full_confirmed_amount_pays() {
    let (db, id) = placed().await;
    let row = payment::start(&db, id, "yookassa", "k1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((row.amount, row.currency.as_str()), (499_000, "RUB"));
    payment::attach(&db, row.id, "p-1", "pending", Some("https://pay.test/1"))
        .await
        .unwrap();
    assert_eq!(payment::pending(&db, id).await.unwrap().unwrap().id, row.id);

    let settle = |status: &'static str, paid: bool, amount: i64, cur: &'static str| {
        let db = db.clone();
        async move {
            payment::settle(&db, "yookassa", "p-1", status, paid, amount, cur)
                .await
                .unwrap()
        }
    };
    assert_eq!(settle("succeeded", true, 1, "RUB").await, Settled::Mismatch);
    assert_eq!(
        settle("succeeded", true, 499_000, "USD").await,
        Settled::Mismatch
    );
    assert_eq!(
        payment::settle(&db, "other", "p-1", "succeeded", true, 499_000, "RUB")
            .await
            .unwrap(),
        Settled::Unknown
    );
    assert!(!order_admin::get(&db, id).await.unwrap().unwrap().paid);
    let hook = bystrex_db::webhooks::add(&db, "https://h.example/", &["order.paid"], false, "s")
        .await
        .unwrap();
    assert_eq!(
        settle("succeeded", true, 499_000, "RUB").await,
        Settled::Saved(true)
    );
    assert!(order_admin::get(&db, id).await.unwrap().unwrap().paid);
    let queued = bystrex_db::webhooks::delivery::log(&db, hook, 10)
        .await
        .unwrap();
    assert_eq!(queued.len(), 1, "one order.paid webhook");
    assert_eq!(queued[0].event, "order.paid");
    // A repeated notification does not pay twice.
    assert_eq!(
        settle("succeeded", true, 499_000, "RUB").await,
        Settled::Saved(false)
    );
    // A paid order takes no new attempt.
    assert!(payment::start(&db, id, "yookassa", "k2")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn canceled_order_takes_no_payment() {
    let (db, id) = placed().await;
    order_admin::set_canceled(&db, id, true).await.unwrap();
    assert!(payment::start(&db, id, "yookassa", "k1")
        .await
        .unwrap()
        .is_none());
    assert!(payment::of_order(&db, id).await.unwrap().is_empty());
}

#[tokio::test]
async fn order_canceled_while_paying_stays_unpaid() {
    let (db, id) = placed().await;
    let row = payment::start(&db, id, "yookassa", "k1")
        .await
        .unwrap()
        .unwrap();
    payment::attach(&db, row.id, "p-1", "pending", None)
        .await
        .unwrap();
    order_admin::set_canceled(&db, id, true).await.unwrap();
    let done = payment::settle(&db, "yookassa", "p-1", "succeeded", true, 499_000, "RUB")
        .await
        .unwrap();
    assert_eq!(done, Settled::Saved(false));
    assert!(!order_admin::get(&db, id).await.unwrap().unwrap().paid);
    assert_eq!(
        payment::of_order(&db, id).await.unwrap()[0].status,
        "succeeded"
    );
}
