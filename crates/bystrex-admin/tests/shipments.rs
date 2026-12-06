#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Send to СДЭК" from the orders list against a test server: the parcel is
//! registered once, its waybill and status are read; a refusal shows as an
//! error; the action needs the form token.

mod common;

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::delivery::{self, Chosen};
use bystrex_db::sale::{self, basket, order, Buyer};
use common::{repo, TestSite};
use serde_json::{json, Value};

const LIST: &str = "/bitrix/admin/sale_order.php?lang=ru";
const SECRET_ENV: &str = "BYSTREX_TEST_ADMIN_CDEK_SECRET";
const UUID: &str = "72753031-1b5a-4bcb-9e0e-2a4f1c2d3e4f";

#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<Value>>>);

async fn token() -> Json<Value> {
    Json(json!({"access_token": "tok", "expires_in": 3600}))
}

async fn create(State(seen): State<Seen>, Json(b): Json<Value>) -> Json<Value> {
    seen.0.lock().unwrap().push(b);
    Json(json!({"entity": {"uuid": UUID}, "requests": [{"state": "ACCEPTED"}]}))
}

async fn status(Path(uuid): Path<String>) -> Json<Value> {
    Json(
        json!({"entity": {"uuid": uuid, "cdek_number": "1106321645", "statuses": [{"code": "ACCEPTED"}]}}),
    )
}

async fn cdek() -> (String, Seen) {
    let seen = Seen::default();
    let app = Router::new()
        .route("/v2/oauth/token", post(token))
        .route("/v2/orders", post(create))
        .route("/v2/orders/{uuid}", get(status))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/v2"), seen)
}

#[tokio::test]
async fn order_is_sent_to_cdek_and_tracked() {
    let (api, seen) = cdek().await;
    std::env::set_var(SECRET_ENV, "test_secret");
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text.replace("shop = false", "").replacen(
        "catalog = false",
        "catalog = true\nshop = true",
        1,
    );
    std::fs::write(
        &config,
        format!("{text}\n[delivery.cdek]\naccount = \"acc\"\nsecret_env = \"{SECRET_ENV}\"\napi = \"{api}\"\nfrom_postal = \"101000\"\nshipment_point = \"MSK1\"\nto_point = 136\n"),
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
    let drill: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = 't-drill'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    sqlx::query("UPDATE catalog_products SET weight = 1500, length = 305, width = 120 WHERE element_id = ?1")
        .bind(drill)
        .execute(site.db.write())
        .await
        .unwrap();
    let me = basket::guest(&site.db, "hash-a").await.unwrap();
    basket::add(&site.db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let buyer = Buyer {
        name: "Test Buyer".into(),
        email: "buyer@example.test".into(),
        phone: "+79990000000".into(),
        ..Buyer::default()
    };
    let chosen = Chosen {
        service: "cdek:136".into(),
        price: 41_235,
        currency: "RUB".into(),
        point: Some("NSK7".into()),
        zip: Some("630000".into()),
        days: "2–4".into(),
    };
    let id = order::place_with(&site.db, me, None, &buyer, Some(&chosen))
        .await
        .unwrap()
        .unwrap();
    site.user("admin", &[1]).await;
    let mut admin = site.login("admin").await;

    let list = admin.get(LIST).await;
    assert!(list.body.contains(&format!("ship:{id}")), "{}", list.body);
    // Without the token nothing goes to СДЭК.
    admin.post(LIST, &format!("row_action=ship:{id}")).await;
    assert!(seen.0.lock().unwrap().is_empty());

    let r = admin.submit(LIST, &format!("row_action=ship:{id}")).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let sent = seen.0.lock().unwrap()[0].clone();
    assert_eq!(sent["delivery_point"], "NSK7");
    assert_eq!(sent["shipment_point"], "MSK1");
    assert_eq!(sent["number"], id.to_string());
    assert_eq!(sent["packages"][0]["items"][0]["ware_key"], "t-drill");
    let pack = &sent["packages"][0];
    let sizes = [
        &pack["weight"],
        &pack["length"],
        &pack["width"],
        &pack["height"],
    ];
    assert_eq!(
        sizes,
        [&json!(1500), &json!(31), &json!(12), &json!(1)],
        "sizes from the product"
    );
    assert_eq!(
        delivery::tracked(&site.db, id)
            .await
            .unwrap()
            .uuid
            .as_deref(),
        Some(UUID)
    );

    // A second send is refused: one parcel per order.
    admin.get(LIST).await;
    let again = admin.submit(LIST, &format!("row_action=ship:{id}")).await;
    assert!(again.body.contains("already sent"), "{}", again.body);
    assert_eq!(seen.0.lock().unwrap().len(), 1);

    admin.get(LIST).await;
    let r = admin.submit(LIST, &format!("row_action=track:{id}")).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let card = admin
        .get(&format!(
            "/bitrix/admin/sale_order_view.php?lang=ru&ID={id}"
        ))
        .await;
    assert!(
        card.body.contains("1106321645") && card.body.contains("ACCEPTED"),
        "{}",
        card.body
    );

    // The background check skips a parcel read less than an hour ago.
    assert_eq!(site.state.run_cdek_tracking().await, 0);
    let age = |status: &'static str| {
        let db = site.db.clone();
        async move {
            sqlx::query(
                "UPDATE sale_orders SET delivery_status = ?2,
                     updated_at = datetime('now', '-2 hours') WHERE id = ?1",
            )
            .bind(id)
            .bind(status)
            .execute(db.write())
            .await
            .unwrap();
        }
    };
    age("CREATED").await;
    assert_eq!(site.state.run_cdek_tracking().await, 1);
    let t = delivery::tracked(&site.db, id).await.unwrap();
    assert_eq!(t.status.as_deref(), Some("ACCEPTED"));
    // A delivered parcel is not asked about any more.
    age("DELIVERED").await;
    assert_eq!(site.state.run_cdek_tracking().await, 0);
}
