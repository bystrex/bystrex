#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Checkout on the storefront: the `bx:sale.order.ajax` form places an order
//! from the basket and shows it to the buyer; a refused form keeps the entered
//! values; another visitor cannot see the order or place one with a foreign token.

mod common;
mod shop;

use axum::http::StatusCode;
use shop::{new_visitor, page_at, post, post_to, sessid, shop};

const MAKE: &str = "/personal/order/make/";

fn order_form(s: &str, name: &str, email: &str) -> String {
    format!(
        "confirmorder=Y&sessid={s}&ORDER_PROP_NAME={name}&ORDER_PROP_EMAIL={email}\
         &ORDER_PROP_PHONE=%2B0+000&ORDER_PROP_ADDRESS=Test+street+1&ORDER_DESCRIPTION="
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn buyer_places_an_order() {
    let (_site, state, drill, _) = shop().await;
    let me = new_visitor(&state).await;
    let s = sessid(&me);
    let empty = page_at(&state, MAKE, &me).await.body;
    assert!(empty.contains("bx-order-empty"), "{empty}");

    post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&quantity=2&sessid={s}"),
    )
    .await;
    let form = page_at(&state, MAKE, &me).await.body;
    assert!(
        form.contains("ORDER_PROP_EMAIL") && form.contains(&s),
        "{form}"
    );

    let r = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &order_form(&s, "Test+Buyer", "buyer%40example.test"),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    let to = r.location.unwrap();
    assert!(to.starts_with("/personal/order/make/?ORDER_ID="), "{to}");
    let done = page_at(&state, &to, &me).await.body;
    assert!(
        done.contains("is placed") && done.contains("Drill"),
        "{done}"
    );
    // The basket is empty after checkout.
    let basket = page_at(&state, "/personal/cart/", &me).await.body;
    assert!(basket.contains("bx-basket-empty"), "{basket}");

    // Another visitor does not see the order by its number.
    let other = new_visitor(&state).await;
    let theirs = page_at(&state, &to, &other).await.body;
    assert!(
        !theirs.contains("is placed") && !theirs.contains("Test street"),
        "{theirs}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_checkout_keeps_values_and_escapes_them() {
    let (_site, state, drill, _) = shop().await;
    let me = new_visitor(&state).await;
    let s = sessid(&me);
    post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&sessid={s}"),
    )
    .await;

    let r = post_to(
        &state,
        MAKE,
        Some(&me),
        None,
        &order_form(&s, "%3Cscript%3Ex%3C%2Fscript%3E", "not-an-email"),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains("bx-order-error"), "{}", r.body);
    assert!(r.body.contains("value=\"&lt;scr"), "{}", r.body);
    assert!(!r.body.contains("<script>x"), "{}", r.body);
    let orders: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sale_orders")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(orders, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn checkout_needs_the_visitor_token() {
    let (_site, state, drill, _) = shop().await;
    let me = new_visitor(&state).await;
    let other = new_visitor(&state).await;
    let s = sessid(&me);
    post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&sessid={s}"),
    )
    .await;
    let good = "Test+Buyer";
    let email = "buyer%40example.test";
    // No token, another visitor's token, a foreign page.
    for (token, origin, sid) in [
        (Some(me.as_str()), None, String::new()),
        (Some(me.as_str()), None, sessid(&other)),
        (Some(me.as_str()), Some("https://evil.example"), s.clone()),
    ] {
        let r = post_to(&state, MAKE, token, origin, &order_form(&sid, good, email)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN);
    }
    let orders: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sale_orders")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(orders, 0);
}
