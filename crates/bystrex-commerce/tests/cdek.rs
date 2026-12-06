#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The СДЭК client against a local test server: one token for several calls,
//! a price read without floating point, refused answers and unsafe point codes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use bystrex_commerce::cdek::{
    minor, Cdek, CdekError, Destination, Location, Origin, Package, Shipment, ShipmentItem,
};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Default)]
struct Tokens(Arc<AtomicUsize>);

async fn token(
    State(t): State<Tokens>,
    Form(f): Form<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    if f.get("client_secret").map(String::as_str) != Some("s3cret") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    t.0.fetch_add(1, Ordering::SeqCst);
    Ok(Json(
        json!({"access_token": "tok", "token_type": "bearer", "expires_in": 3600}),
    ))
}

fn authorized(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer tok")
}

async fn tariff(h: HeaderMap, Json(b): Json<Value>) -> Result<Json<Value>, StatusCode> {
    if !authorized(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if b["to_location"]["code"] == 0 {
        return Ok(Json(
            json!({"errors": [{"code": "x", "message": "Unknown city"}]}),
        ));
    }
    assert_eq!(b["packages"][0]["weight"], 1500);
    Ok(Json(
        json!({"delivery_sum": 400.1, "total_sum": 412.35, "currency": "RUB",
                   "period_min": 2, "period_max": 4}),
    ))
}

async fn points(
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    if !authorized(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    assert_eq!(q.get("city_code").map(String::as_str), Some("44"));
    Ok(Json(json!([
        {"code": "MSK123", "name": "On Tverskaya", "type": "PVZ",
         "location": {"address": "Tverskaya 1\u{7}"}, "work_time": "Mon-Fri 10-20"},
        {"code": "../../admin?x", "name": "bad", "location": {"address": ""}},
    ])))
}

const UUID: &str = "72753031-1b5a-4bcb-9e0e-2a4f1c2d3e4f";

async fn create(h: HeaderMap, Json(b): Json<Value>) -> Result<Json<Value>, StatusCode> {
    if !authorized(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    assert_eq!(b["delivery_point"], "NSK7");
    assert_eq!(b["shipment_point"], "MSK1");
    assert_eq!(b["packages"][0]["items"][0]["cost"], json!(4990.0));
    assert_eq!(b["recipient"]["phones"][0]["number"], "+79990000000");
    if b["number"] == "666" {
        return Ok(Json(json!({"entity": {"uuid": "../../x"}})));
    }
    Ok(Json(
        json!({"entity": {"uuid": UUID}, "requests": [{"state": "ACCEPTED"}]}),
    ))
}

async fn status(h: HeaderMap, Path(uuid): Path<String>) -> Result<Json<Value>, StatusCode> {
    if !authorized(&h) || uuid != UUID {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(
        json!({"entity": {"uuid": uuid, "cdek_number": "1106321645",
        "statuses": [{"code": "DELIVERED"}, {"code": "CREATED"}]}}),
    ))
}

async fn server() -> (String, Tokens) {
    let tokens = Tokens::default();
    let app = Router::new()
        .route("/v2/oauth/token", post(token))
        .route("/v2/calculator/tariff", post(tariff))
        .route("/v2/deliverypoints", get(points))
        .route("/v2/orders", post(create))
        .route("/v2/orders/{uuid}", get(status))
        .with_state(tokens.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    (format!("http://{addr}/v2"), tokens)
}

const BOX: Package = Package {
    weight: 1500,
    length: 30,
    width: 20,
    height: 10,
};

#[tokio::test]
async fn quotes_and_points() {
    let (api, tokens) = server().await;
    let cdek = Cdek::with_api("acc", "s3cret", &api).unwrap();
    let q = cdek
        .quote(
            136,
            &Location::City(44),
            &Location::Postal("630000".into()),
            &[BOX],
        )
        .await
        .unwrap();
    assert_eq!(
        (q.price, q.currency.as_str(), q.days_min, q.days_max),
        (41_235, "RUB", 2, 4)
    );

    let err = cdek
        .quote(136, &Location::City(44), &Location::City(0), &[BOX])
        .await
        .unwrap_err();
    assert!(matches!(err, CdekError::Refused { ref message, .. } if message == "Unknown city"));

    let list = cdek.points(&Location::City(44)).await.unwrap();
    assert_eq!(list.len(), 1, "a code with unsafe characters is dropped");
    assert_eq!(
        list[0].address, "Tverskaya 1",
        "control characters are dropped"
    );
    assert_eq!(
        tokens.0.load(Ordering::SeqCst),
        1,
        "one token for all calls"
    );

    assert!(matches!(
        cdek.quote(136, &Location::City(44), &Location::City(1), &[])
            .await,
        Err(CdekError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_wrong_secret_is_refused() {
    let (api, _) = server().await;
    let cdek = Cdek::with_api("acc", "wrong", &api).unwrap();
    assert!(matches!(
        cdek.points(&Location::City(44)).await,
        Err(CdekError::Refused { status: 401, .. })
    ));
    assert!(Cdek::with_api("", "x", &api).is_err());
}

#[test]
fn prices_are_read_as_text() {
    assert_eq!(minor(&json!(0.1), "RUB"), Some(10));
    assert_eq!(minor(&json!(1234.5), "RUB"), Some(123_450));
    assert_eq!(minor(&json!("99.99"), "RUB"), Some(9_999));
    assert_eq!(minor(&json!(null), "RUB"), None);
}

#[tokio::test]
async fn registers_and_tracks_a_parcel() {
    let (api, _) = server().await;
    let cdek = Cdek::with_api("acc", "s3cret", &api).unwrap();
    let mut s = Shipment {
        number: "7".into(),
        tariff: 136,
        from: Origin::Point("MSK1".into()),
        to: Destination::Point("NSK7".into()),
        recipient_name: "Test".into(),
        recipient_phone: "+79990000000".into(),
        package: BOX,
        items: vec![ShipmentItem {
            name: "Drill".into(),
            ware_key: "t-drill".into(),
            amount: 1,
            weight: 1500,
            cost: 499_000,
        }],
    };
    let uuid = cdek.create_order(&s).await.unwrap();
    let t = cdek.order_status(&uuid).await.unwrap();
    assert_eq!(
        (t.number.as_deref(), t.status.as_deref()),
        (Some("1106321645"), Some("DELIVERED"))
    );
    // A malformed uuid from the answer is not stored or put into an address.
    s.number = "666".into();
    assert!(matches!(
        cdek.create_order(&s).await,
        Err(CdekError::Malformed(_))
    ));
    assert!(matches!(
        cdek.order_status("../../admin").await,
        Err(CdekError::Invalid(_))
    ));
    s.recipient_phone.clear();
    assert!(matches!(
        cdek.create_order(&s).await,
        Err(CdekError::Invalid(_))
    ));
}
