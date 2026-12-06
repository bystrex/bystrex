#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Checkout from the basket on `fixtures/catalog.json`: prices are fixed at
//! checkout, delayed rows stay, and refusals: an empty basket, a product that
//! lost its price, bad buyer fields, a foreign order.

use std::path::PathBuf;

use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::{self, basket, order, Buyer, OrderError};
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

fn buyer() -> Buyer {
    Buyer {
        name: " Test Buyer ".into(),
        email: "buyer@example.test".into(),
        phone: "+0 000".into(),
        address: "Test street 1".into(),
        comment: String::new(),
    }
}

#[tokio::test]
async fn checkout_fixes_prices_and_keeps_delayed_rows() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let blue = element(&db, "t-saw#blue").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    basket::add(&db, me, drill, Fixed(20_000), "")
        .await
        .unwrap()
        .unwrap();
    let later = basket::add(&db, me, blue, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    basket::set_delay(&db, me, later, true).await.unwrap();

    let id = order::place(&db, me, None, &buyer())
        .await
        .unwrap()
        .unwrap();
    let o = order::of_owner(&db, me, id).await.unwrap().unwrap();
    assert_eq!(o.name, "Test Buyer");
    assert_eq!(
        (o.price, o.currency.as_str(), o.status.as_str()),
        (998_000, "RUB", "N")
    );
    assert_eq!(o.lines.len(), 1);
    assert_eq!(o.lines[0].price, 499_000);

    // The basket keeps only the delayed row.
    let b = basket::get(&db, me).await.unwrap();
    assert_eq!(b.items.len(), 1);
    assert!(b.items[0].delay);

    // A later price change does not touch the order.
    sqlx::query("UPDATE catalog_prices SET amount = amount * 2")
        .execute(db.write())
        .await
        .unwrap();
    let o = order::of_owner(&db, me, id).await.unwrap().unwrap();
    assert_eq!(o.price, 998_000);

    // The new order event is queued with the order.
    let fields: String =
        sqlx::query_scalar("SELECT fields FROM mail_events WHERE event_code = 'SALE_NEW_ORDER'")
            .fetch_one(db.read())
            .await
            .unwrap();
    let fields: serde_json::Value = serde_json::from_str(&fields).unwrap();
    assert_eq!(fields["ORDER_ID"], id.to_string());
    assert_eq!(fields["EMAIL"], "buyer@example.test");
    assert!(
        fields["ORDER_LIST"]
            .as_str()
            .unwrap()
            .contains("Drill — 2 × "),
        "{fields}"
    );
    let templates: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mail_templates WHERE event_code = 'SALE_NEW_ORDER'",
    )
    .fetch_one(db.read())
    .await
    .unwrap();
    assert_eq!(templates, 2);

    assert!(order::cancel(&db, me, id).await.unwrap());
    assert!(!order::cancel(&db, me, id).await.unwrap());
}

#[tokio::test]
async fn checkout_refuses_bad_input() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    let place = |b: Buyer| {
        let db = db.clone();
        async move { order::place(&db, me, None, &b).await.unwrap() }
    };
    assert_eq!(place(buyer()).await, Err(OrderError::Empty));
    basket::add(&db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();

    let cases = [
        (
            Buyer {
                name: "  ".into(),
                ..buyer()
            },
            OrderError::Required("name"),
        ),
        (
            Buyer {
                email: "no-at".into(),
                ..buyer()
            },
            OrderError::Email,
        ),
        (
            Buyer {
                email: "a@b@c.test".into(),
                ..buyer()
            },
            OrderError::Email,
        ),
        (
            Buyer {
                email: "a@localhost".into(),
                ..buyer()
            },
            OrderError::Email,
        ),
        // Header injection into a later notification mail.
        (
            Buyer {
                email: "a@b.test\r\nBcc: x@y.test".into(),
                ..buyer()
            },
            OrderError::TooLong("email"),
        ),
        (
            Buyer {
                name: "x".repeat(order::MAX_NAME + 1),
                ..buyer()
            },
            OrderError::TooLong("name"),
        ),
        (
            Buyer {
                comment: "y".repeat(order::MAX_COMMENT + 1),
                ..buyer()
            },
            OrderError::TooLong("comment"),
        ),
    ];
    for (b, want) in cases {
        assert_eq!(place(b).await, Err(want));
    }

    // A product that lost its price stops checkout instead of vanishing from it.
    sqlx::query("DELETE FROM catalog_prices WHERE element_id = ?1")
        .bind(drill)
        .execute(db.write())
        .await
        .unwrap();
    assert!(matches!(
        place(buyer()).await,
        Err(OrderError::Unavailable(_))
    ));
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sale_orders")
        .fetch_one(db.read())
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn foreign_orders_are_hidden() {
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let me = basket::guest(&db, "hash-a").await.unwrap();
    let other = basket::guest(&db, "hash-b").await.unwrap();
    basket::add(&db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let id = order::place(&db, me, None, &buyer())
        .await
        .unwrap()
        .unwrap();
    assert!(order::of_owner(&db, other, id).await.unwrap().is_none());
    assert!(!order::cancel(&db, other, id).await.unwrap());
    assert!(order::of_owner(&db, me, id).await.unwrap().is_some());
}

#[tokio::test]
async fn admin_lists_filters_and_processes_orders() {
    use bystrex_db::sale::order_admin::{self, Filter};
    let db = db().await;
    let drill = element(&db, "t-drill").await;
    let mut ids = Vec::new();
    for (hash, email) in [("h1", "one@example.test"), ("h2", "two@example.test")] {
        let me = basket::guest(&db, hash).await.unwrap();
        basket::add(&db, me, drill, Fixed::ONE, "")
            .await
            .unwrap()
            .unwrap();
        let b = Buyer {
            email: email.into(),
            ..buyer()
        };
        ids.push(order::place(&db, me, None, &b).await.unwrap().unwrap());
    }
    let (rows, total) = order_admin::list(&db, &Filter::default(), 1, 20)
        .await
        .unwrap();
    assert_eq!(total, 2);
    assert_eq!(rows[0].id, ids[1], "newest first");
    let only = Filter {
        buyer: "TWO@".into(),
        ..Filter::default()
    };
    let (rows, total) = order_admin::list(&db, &only, 1, 20).await.unwrap();
    assert_eq!((total, rows[0].id), (1, ids[1]));
    // A filter value is data, not SQL.
    let odd = Filter {
        buyer: "' OR 1=1 --".into(),
        ..Filter::default()
    };
    assert_eq!(order_admin::list(&db, &odd, 1, 20).await.unwrap().1, 0);

    assert!(order_admin::set_paid(&db, ids[0], true).await.unwrap());
    assert!(!order_admin::set_paid(&db, ids[0], true).await.unwrap());
    // A paid order is not canceled; a canceled one is not paid.
    assert!(!order_admin::set_canceled(&db, ids[0], true).await.unwrap());
    assert!(order_admin::set_canceled(&db, ids[1], true).await.unwrap());
    assert!(!order_admin::set_paid(&db, ids[1], true).await.unwrap());
    let paid = Filter {
        paid: Some(true),
        ..Filter::default()
    };
    assert_eq!(order_admin::list(&db, &paid, 1, 20).await.unwrap().1, 1);
    let o = order_admin::get(&db, ids[1]).await.unwrap().unwrap();
    assert!(o.canceled && !o.paid);
}
