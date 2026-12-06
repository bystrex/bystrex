#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The shop end to end: basket → order → payment in ЮKassa test mode →
//! export to 1C. The payment is confirmed through the provider notification
//! address (checked by asking the provider again), and 1C receives the order
//! as paid; after its confirmation the order is not sent again.

mod common;
mod onec;

use axum::body::Body;
use axum::extract::Path;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::{self, basket, order, order_admin, payment, Buyer};
use common::repo;
use onec::{call, Exchange};
use serde_json::{json, Value};
use tower::ServiceExt;

const SECRET_ENV: &str = "BYSTREX_TEST_E2E_YOOKASSA_SECRET";
const SALE: &str = "/bitrix/admin/1c_exchange.php?type=sale";
const NOTIFY: &str = "/bitrix/tools/sale_ps_result.php";

async fn payment_object(Path(id): Path<String>) -> Json<Value> {
    Json(json!({
        "id": id, "status": "succeeded", "paid": true, "test": true,
        "amount": {"value": "4990.00", "currency": "RUB"},
        "metadata": {"order_id": "1"},
    }))
}

async fn kassa() -> String {
    let app = Router::new().route("/v3/payments/{id}", get(payment_object));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}/v3")
}

#[tokio::test(flavor = "multi_thread")]
async fn basket_order_payment_and_1c_export() {
    let api = kassa().await;
    std::env::set_var(SECRET_ENV, "test_secret");
    let site = onec::site().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text.replace("shop = false", "").replacen(
        "catalog = true",
        "catalog = true\nshop = true",
        1,
    );
    std::fs::write(
        &config,
        format!("{text}\n[payment]\nprovider = \"yookassa\"\nshop_id = \"100500\"\nsecret_env = \"{SECRET_ENV}\"\napi = \"{api}\"\n"),
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    import::run_with(
        &site.db,
        Reader::open(&repo().join("fixtures/catalog.json")).unwrap(),
        opts,
    )
    .await
    .unwrap();
    sale::ensure(&site.db).await.unwrap();

    // Basket and order.
    let drill: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = 't-drill'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let me = basket::guest(&site.db, "hash-e2e").await.unwrap();
    basket::add(&site.db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let buyer = Buyer {
        name: "Test Buyer".into(),
        email: "buyer@example.test".into(),
        ..Buyer::default()
    };
    let id = order::place(&site.db, me, None, &buyer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(id, 1, "the test provider answers for order 1");

    // Payment in test mode, confirmed by the provider notification.
    let row = payment::start(&site.db, id, "yookassa", "e2e-key")
        .await
        .unwrap()
        .unwrap();
    payment::attach(&site.db, row.id, "pay-e2e", "pending", None)
        .await
        .unwrap();
    let note = json!({"type": "notification", "event": "payment.succeeded",
        "object": {"id": "pay-e2e", "status": "succeeded", "paid": true}});
    let request = Request::post(NOTIFY)
        .header("content-type", "application/json")
        .body(Body::from(note.to_string()))
        .unwrap();
    let router = bystrex_admin::router(site.state.clone()).unwrap();
    let answer = router.oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert!(order_admin::get(&site.db, id).await.unwrap().unwrap().paid);

    // Export to 1C.
    let ex = Exchange::connect(&site, "1c").await;
    let get = |mode: &'static str| {
        let uri = format!("{SALE}&mode={mode}&sessid={}", ex.sessid);
        let cookie = ex.cookie.clone();
        let site = &site;
        async move {
            call(site, "GET", &uri, &[("cookie", cookie)], Vec::new())
                .await
                .text
        }
    };
    let xml = get("query").await;
    assert!(xml.contains(&format!("<Номер>{id}</Номер>")), "{xml}");
    assert!(xml.contains("<Сумма>4990.00</Сумма>"), "{xml}");
    assert!(
        xml.contains("<Наименование>Заказ оплачен</Наименование><Значение>true</Значение>"),
        "{xml}"
    );
    assert!(get("success").await.starts_with("success"));
    assert!(!get("query").await.contains("<Документ>"));
}
