#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The ЮKassa client against a local test server: the request it sends, the
//! answer it takes, and the answers it refuses.

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use bystrex_commerce::yookassa::YooKassa;
use bystrex_commerce::{
    Customer, NewPayment, PaymentError, PaymentProvider, PaymentStatus, Receipt, ReceiptItem,
};
use bystrex_core::money::Fixed;
use serde_json::{json, Value};

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<(HeaderMap, Value)>>>);

async fn create(
    State(seen): State<Seen>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let order = body["metadata"]["order_id"].clone();
    let amount = body["amount"].clone();
    seen.0.lock().unwrap().push((headers, body));
    let url = if order == "666" {
        "http://evil.test/pay"
    } else {
        "https://yoomoney.test/pay?id=2d"
    };
    Json(json!({
        "id": "2d0f-test", "status": "pending", "paid": false, "test": true,
        "amount": amount, "metadata": {"order_id": order},
        "confirmation": {"type": "redirect", "confirmation_url": url},
    }))
}

async fn fetch(Path(id): Path<String>) -> Result<Json<Value>, StatusCode> {
    if id != "2d0f-test" {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(json!({
        "id": id, "status": "succeeded", "paid": true, "test": true,
        "amount": {"value": "9980.00", "currency": "RUB"}, "metadata": {"order_id": "7"},
    })))
}

async fn server() -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/v3/payments", post(create))
        .route("/v3/payments/{id}", get(fetch))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/v3"), seen)
}

fn payment(order_id: i64) -> NewPayment {
    NewPayment {
        order_id,
        amount: 998_000,
        currency: "RUB".into(),
        description: "Order No. 7".into(),
        return_url: "https://shop.test/personal/order/?ORDER_ID=7".into(),
        idempotence_key: "key-1".into(),
        receipt: Some(Receipt {
            customer: Customer {
                email: Some("buyer@example.test".into()),
                phone: None,
            },
            items: vec![ReceiptItem {
                description: "Drill".into(),
                quantity: Fixed(20_000),
                price: 499_000,
                vat_code: 4,
                subject: "commodity".into(),
                mode: "full_payment".into(),
                mark_code: Some("010460406000600021N4N57RSCBUZTQ".into()),
            }],
        }),
    }
}

#[tokio::test]
async fn creates_and_fetches_a_payment() {
    let (api, seen) = server().await;
    let kassa = YooKassa::with_api("100500", "test_secret", &api).unwrap();
    let p = kassa.create(&payment(7)).await.unwrap();
    assert_eq!(p.status, PaymentStatus::Pending);
    assert_eq!(p.amount, 998_000);
    assert_eq!(p.order_id, Some(7));
    assert!(p.confirmation_url.unwrap().starts_with("https://"));

    let (headers, body) = seen.0.lock().unwrap()[0].clone();
    assert_eq!(headers["idempotence-key"], "key-1");
    assert!(headers["authorization"]
        .to_str()
        .unwrap()
        .starts_with("Basic "));
    assert_eq!(body["amount"]["value"], "9980.00");
    assert_eq!(body["receipt"]["items"][0]["quantity"], "2.000");
    assert!(body["receipt"]["items"][0]["mark_code_info"]["gs_1m"].is_string());

    let paid = kassa.fetch("2d0f-test").await.unwrap();
    assert!(paid.paid);
    assert_eq!(paid.status, PaymentStatus::Succeeded);
}

#[tokio::test]
async fn refuses_bad_requests_and_answers() {
    let (api, _) = server().await;
    let kassa = YooKassa::with_api("100500", "test_secret", &api).unwrap();
    // A path in the id does not reach the provider.
    assert!(matches!(
        kassa.fetch("../refunds").await,
        Err(PaymentError::Invalid(_))
    ));
    assert!(matches!(
        kassa.fetch("other").await,
        Err(PaymentError::Refused { status: 404, .. })
    ));
    // A plain-HTTP payment page is not taken.
    assert!(matches!(
        kassa.create(&payment(666)).await,
        Err(PaymentError::Malformed(_))
    ));
    // A receipt that does not add up is not sent.
    let mut wrong = payment(7);
    wrong.amount = 1;
    assert!(matches!(
        kassa.create(&wrong).await,
        Err(PaymentError::Invalid(_))
    ));
    assert!(YooKassa::new("", "x").is_err());
}
