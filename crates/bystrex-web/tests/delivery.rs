#![allow(clippy::unwrap_used, clippy::expect_used)]
//! СДЭК at checkout against a test server: the page shows prices and pickup
//! points for a postal code; the order gets the price the shop asked for, not
//! one from the form; an unknown tariff, a foreign point and a missing postal
//! code are refused.

mod common;
mod shop;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use bystrex_db::sale::order_admin;
use serde_json::{json, Value};
use shop::{new_visitor, page_at, post as post_form, post_to, sessid, shop};

const MAKE: &str = "/personal/order/make/";
const SECRET_ENV: &str = "BYSTREX_TEST_CDEK_SECRET";

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Value>>>);

async fn token() -> Json<Value> {
    Json(json!({"access_token": "tok", "expires_in": 3600}))
}

async fn tariff(State(seen): State<Seen>, Json(b): Json<Value>) -> Json<Value> {
    seen.0.lock().unwrap().push(b.clone());
    let sum = if b["tariff_code"] == 136 {
        json!(412.35)
    } else {
        json!(650)
    };
    Json(json!({"total_sum": sum, "currency": "RUB", "period_min": 2, "period_max": 4}))
}

async fn points(Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    assert_eq!(q.get("postal_code").map(String::as_str), Some("630000"));
    Json(json!([{"code": "NSK7", "name": "Lenina", "type": "PVZ",
                 "location": {"address": "Lenina 7"}, "work_time": "10-20"}]))
}

async fn cdek() -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/v2/oauth/token", post(token))
        .route("/v2/calculator/tariff", post(tariff))
        .route("/v2/deliverypoints", get(points))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/v2"), seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn order_with_cdek_delivery() {
    let (site, state, drill, _) = shop().await;
    let (api, seen) = cdek().await;
    // Only this test reads this variable.
    std::env::set_var(SECRET_ENV, "test_secret");
    let toml = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &format!(
            "{toml}\n[delivery.cdek]\naccount = \"acc\"\nsecret_env = \"{SECRET_ENV}\"\napi = \"{api}\"\nfrom_postal = \"101000\"\nto_point = 136\nto_door = 137\n"
        ),
    );
    state.reload().await.unwrap();
    sqlx::query("UPDATE catalog_products SET weight = 1500, length = 300 WHERE element_id = ?1")
        .bind(drill)
        .execute(site.db.write())
        .await
        .unwrap();

    let me = new_visitor(&state).await;
    let s = sessid(&me);
    post_form(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&quantity=2&sessid={s}"),
    )
    .await;

    let page = page_at(&state, &format!("{MAKE}?ORDER_PROP_ZIP=630000"), &me)
        .await
        .body;
    assert!(
        page.contains("value=\"cdek:136\"") && page.contains("value=\"cdek:137\""),
        "{page}"
    );
    assert!(page.contains("Lenina 7"), "{page}");
    let asked = seen.0.lock().unwrap()[0].clone();
    assert_eq!(asked["packages"][0]["weight"], 3000, "two drills of 1.5 kg");
    assert_eq!(asked["packages"][0]["length"], 30);

    let buyer =
        format!("confirmorder=Y&sessid={s}&ORDER_PROP_NAME=Test&ORDER_PROP_EMAIL=b%40example.test");
    // Refused: no postal code, an unknown tariff, a point СДЭК does not list.
    for (bad, why) in [
        ("&DELIVERY_ID=cdek:136&CDEK_POINT=NSK7", "postal code"),
        (
            "&ORDER_PROP_ZIP=630000&DELIVERY_ID=cdek:1&CDEK_POINT=NSK7",
            "choose a delivery",
        ),
        (
            "&ORDER_PROP_ZIP=630000&DELIVERY_ID=cdek:136&CDEK_POINT=MSK1",
            "pickup point",
        ),
    ] {
        let r = post_to(&state, MAKE, Some(&me), None, &format!("{buyer}{bad}")).await;
        assert!(
            r.location.is_none() && r.body.contains(why),
            "{bad}: {}",
            r.body
        );
    }

    // A price in the form is ignored: the shop asks СДЭК.
    let placed = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &format!(
            "{buyer}&ORDER_PROP_ZIP=630000&DELIVERY_ID=cdek:136&CDEK_POINT=NSK7&DELIVERY_PRICE=1"
        ),
    )
    .await;
    let to = placed.location.expect("placed");
    let id: i64 = to.rsplit('=').next().unwrap().parse().unwrap();
    let order = order_admin::get(&site.db, id).await.unwrap().unwrap();
    assert_eq!(order.price, 998_000 + 41_235);
    let d = order.delivery.unwrap();
    assert_eq!(
        (d.service.as_str(), d.price, d.point.as_deref()),
        ("cdek:136", 41_235, Some("NSK7"))
    );
    let page = page_at(&state, &to, &me).await.body;
    assert!(page.contains("pickup point NSK7"), "{page}");
}
