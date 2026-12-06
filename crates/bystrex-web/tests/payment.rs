#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Paying an order with ЮKassa in test mode: the "Pay" button sends the buyer
//! to the provider's page, the provider's notification is checked by asking it
//! again, and only a confirmed full amount marks the order paid. A forged
//! notification, a foreign order and a missing token change nothing.

mod common;
mod shop;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use bystrex_db::sale::order_admin;
use serde_json::{json, Value};
use shop::{new_visitor, page_at, post as post_form, post_to, send, sessid, shop};

const MAKE: &str = "/personal/order/make/";
const NOTIFY: &str = "/bitrix/tools/sale_ps_result.php";
const SECRET_ENV: &str = "BYSTREX_TEST_YOOKASSA_SECRET";

/// The provider's payments: id → (status, amount, order).
#[derive(Clone, Default)]
struct Kassa(Arc<Mutex<HashMap<String, Stored>>>);

/// Status, amount and order of a stored payment.
type Stored = (String, Value, Value);

impl Kassa {
    fn object(&self, id: &str) -> Option<Value> {
        let map = self.0.lock().unwrap();
        let (status, amount, order) = map.get(id)?;
        Some(json!({
            "id": id, "status": status, "paid": status == "succeeded", "test": true,
            "amount": amount, "metadata": {"order_id": order},
            "confirmation": {"type": "redirect", "confirmation_url": format!("https://yoomoney.test/checkout?id={id}")},
        }))
    }
}

async fn create(State(k): State<Kassa>, Json(body): Json<Value>) -> Json<Value> {
    let id = format!("pay-{}", k.0.lock().unwrap().len() + 1);
    k.0.lock().unwrap().insert(
        id.clone(),
        (
            "pending".into(),
            body["amount"].clone(),
            body["metadata"]["order_id"].clone(),
        ),
    );
    Json(k.object(&id).unwrap())
}

async fn fetch(State(k): State<Kassa>, Path(id): Path<String>) -> Result<Json<Value>, StatusCode> {
    k.object(&id).map(Json).ok_or(StatusCode::NOT_FOUND)
}

async fn kassa() -> (String, Kassa) {
    let k = Kassa::default();
    let app = Router::new()
        .route("/v3/payments", post(create))
        .route("/v3/payments/{id}", get(fetch))
        .with_state(k.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/v3"), k)
}

async fn notify(state: &bystrex_web::AppState, id: &str) -> StatusCode {
    let body = json!({"type": "notification", "event": "payment.succeeded", "object": {"id": id, "status": "succeeded", "paid": true}});
    let req = Request::post(NOTIFY)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    send(state, req).await.status
}

#[tokio::test(flavor = "multi_thread")]
async fn order_is_paid_through_yookassa_test_mode() {
    let (site, state, drill, _) = shop().await;
    let (api, k) = kassa().await;
    // SAFETY of the test: only this test reads this variable.
    std::env::set_var(SECRET_ENV, "test_secret");
    let toml = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &format!(
            "{toml}\n[payment]\nprovider = \"yookassa\"\nshop_id = \"100500\"\nsecret_env = \"{SECRET_ENV}\"\napi = \"{api}\"\nreceipts = true\nvat_code = 4\n"
        ),
    );
    state.reload().await.unwrap();

    let me = new_visitor(&state).await;
    let s = sessid(&me);
    post_form(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&quantity=2&sessid={s}"),
    )
    .await;
    let placed = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &format!(
            "confirmorder=Y&sessid={s}&ORDER_PROP_NAME=Test&ORDER_PROP_EMAIL=buyer%40example.test"
        ),
    )
    .await;
    let to = placed.location.unwrap();
    let order: i64 = to.rsplit('=').next().unwrap().parse().unwrap();
    let page = page_at(&state, &to, &me).await.body;
    assert!(page.contains("PAY_ORDER"), "{page}");

    // Without the token, or for another visitor, nothing is created.
    let forged = post_to(&state, MAKE, Some(&me), None, &format!("PAY_ORDER={order}")).await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    let other = new_visitor(&state).await;
    let theirs = post_to(
        &state,
        MAKE,
        Some(&other),
        None,
        &format!("PAY_ORDER={order}&sessid={}", sessid(&other)),
    )
    .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND);
    assert!(k.0.lock().unwrap().is_empty());

    let pay = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &format!("PAY_ORDER={order}&sessid={s}"),
    )
    .await;
    assert_eq!(pay.status, StatusCode::SEE_OTHER, "{}", pay.body);
    assert_eq!(
        pay.location.as_deref(),
        Some("https://yoomoney.test/checkout?id=pay-1")
    );
    assert_eq!(k.0.lock().unwrap()["pay-1"].1["value"], "9980.00");
    // Pressing again reuses the waiting payment.
    let again = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &format!("PAY_ORDER={order}&sessid={s}"),
    )
    .await;
    assert_eq!(again.location, pay.location);
    assert_eq!(k.0.lock().unwrap().len(), 1);

    // A notification that claims success is not believed: the provider still says pending.
    assert_eq!(notify(&state, "pay-1").await, StatusCode::OK);
    assert!(
        !order_admin::get(&site.db, order)
            .await
            .unwrap()
            .unwrap()
            .paid
    );
    // An unknown payment and a malformed body change nothing.
    assert_eq!(notify(&state, "pay-404").await, StatusCode::OK);
    assert_eq!(notify(&state, "../x").await, StatusCode::BAD_REQUEST);

    k.0.lock().unwrap().get_mut("pay-1").unwrap().0 = "succeeded".into();
    assert_eq!(notify(&state, "pay-1").await, StatusCode::OK);
    assert!(
        order_admin::get(&site.db, order)
            .await
            .unwrap()
            .unwrap()
            .paid
    );
    let page = page_at(&state, &to, &me).await.body;
    assert!(
        page.contains("is paid") && !page.contains("PAY_ORDER"),
        "{page}"
    );
}
