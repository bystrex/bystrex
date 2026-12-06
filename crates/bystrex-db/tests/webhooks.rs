#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Webhook queue: only subscribed events are queued, personal data only on
//! opt-in, one object's events go in order, a day of failures turns it off.

use bystrex_db::webhooks::{self, delivery, delivery::Outcome};
use bystrex_db::Db;
use serde_json::json;

#[tokio::test]
async fn queue_orders_retries_and_gives_up() {
    let db = Db::memory().await.unwrap();
    let secret = webhooks::new_secret().unwrap();
    let lean = webhooks::add(&db, "https://a.example/h", &["order.paid"], false, &secret)
        .await
        .unwrap();
    let full = webhooks::add(
        &db,
        "https://b.example/h",
        &["order.paid", "order.created"],
        true,
        &secret,
    )
    .await
    .unwrap();
    let data = json!({"id": 7});
    let rich = json!({"id": 7, "email": "x@example.com"});

    assert_eq!(
        delivery::enqueue(&db, "order.created", "order:7", &data, &rich)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        delivery::enqueue(&db, "order.paid", "order:7", &data, &rich)
            .await
            .unwrap(),
        2
    );

    let due = delivery::due(&db, 10).await.unwrap();
    // The paid event for `full` waits for its created event.
    assert_eq!(due.len(), 2);
    let lean_one = due.iter().find(|d| d.webhook_id == lean).unwrap();
    assert!(
        !lean_one.body.contains("email"),
        "no personal data without opt-in"
    );
    let full_one = due.iter().find(|d| d.webhook_id == full).unwrap();
    assert_eq!(full_one.event, "order.created");
    assert!(full_one.body.contains("email"));

    assert_eq!(
        delivery::record(&db, full_one.id, Some(200), "ok", true)
            .await
            .unwrap(),
        Outcome::Delivered
    );
    let next = delivery::due(&db, 10).await.unwrap();
    assert!(next
        .iter()
        .any(|d| d.webhook_id == full && d.event == "order.paid"));

    // A refusal: retried later, the response is cut to 1 KB.
    let long = "x".repeat(5000);
    let out = delivery::record(&db, lean_one.id, Some(500), &long, false)
        .await
        .unwrap();
    assert!(matches!(out, Outcome::Retry(p) if p > 0));
    assert!(!delivery::due(&db, 10)
        .await
        .unwrap()
        .iter()
        .any(|d| d.id == lean_one.id));
    let log = delivery::log(&db, lean, 10).await.unwrap();
    assert_eq!(
        log[0].response.as_deref().map(str::len),
        Some(delivery::MAX_RESPONSE)
    );

    // A day later the next failure turns the subscription off.
    sqlx::query(
        "UPDATE webhook_deliveries SET created_at = datetime('now', '-2 days') WHERE id = ?1",
    )
    .bind(lean_one.id)
    .execute(db.write())
    .await
    .unwrap();
    assert_eq!(
        delivery::record(&db, lean_one.id, None, "", false)
            .await
            .unwrap(),
        Outcome::GaveUp
    );
    let hook = webhooks::get(&db, lean).await.unwrap().unwrap();
    assert!(!hook.active && hook.disabled_reason.is_some());

    // Retry from the admin, but only for its own subscription.
    assert!(!delivery::retry(&db, full, lean_one.id).await.unwrap());
    assert!(delivery::retry(&db, lean, lean_one.id).await.unwrap());
}

#[tokio::test]
async fn unknown_order_queues_nothing() {
    let db = Db::memory().await.unwrap();
    bystrex_db::sale::ensure(&db).await.unwrap();
    webhooks::add(&db, "https://a.example/h", &["order.paid"], true, "s")
        .await
        .unwrap();
    assert_eq!(
        delivery::order_event(&db, "order.paid", 999).await.unwrap(),
        0
    );
}
