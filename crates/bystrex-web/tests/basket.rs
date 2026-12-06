#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The basket on the storefront: the visitor cookie, adding with the form token,
//! the basket block, and refusals: no token, a foreign token, another site's
//! form, another visitor's row.

mod common;
mod shop;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use shop::{new_visitor, page, post, send, sessid, shop};

#[tokio::test(flavor = "multi_thread")]
async fn visitor_adds_buys_and_edits_the_basket() {
    let (_site, state, drill, saw) = shop().await;
    let me = new_visitor(&state).await;
    let s = sessid(&me);
    // The token is on the page; the cookie is not.
    let empty = page(&state, &me).await;
    assert!(empty.body.contains("bx-basket-empty"), "{}", empty.body);
    assert!(!empty.body.contains(&me));
    assert!(empty.cookie.is_none(), "set only once");

    let r = post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&quantity=2&sessid={s}"),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.location.as_deref(), Some("/catalog/"));
    let r = post(
        &state,
        Some(&me),
        None,
        &format!("action=BUY&id={drill}&sessid={s}"),
    )
    .await;
    assert_eq!(r.location.as_deref(), Some("/personal/cart/"));
    // A product with offers is not added; the redirect still comes.
    let r = post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={saw}&sessid={s}"),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);

    let body = page(&state, &me).await.body;
    assert!(body.contains("QUANTITY_") && body.contains(&s), "{body}");
    assert!(!body.contains(&me));
    assert!(body.contains('3'), "{body}");
    let row: i64 = sqlx::query_scalar("SELECT id FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    let r = post(
        &state,
        Some(&me),
        None,
        &format!("BasketRefresh=Y&QUANTITY_{row}=5&sessid={s}"),
    )
    .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    let q: i64 = sqlx::query_scalar("SELECT quantity_e4 FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(q, 50_000);
    post(
        &state,
        Some(&me),
        None,
        &format!("BasketRefresh=Y&DELETE_{row}=Y&sessid={s}"),
    )
    .await;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn attacks_on_the_basket_are_refused() {
    let (_site, state, drill, _) = shop().await;
    let me = new_visitor(&state).await;
    let other = new_visitor(&state).await;
    let s = sessid(&me);
    let add = format!("action=ADD2BASKET&id={drill}");
    let count = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM sale_basket")
            .fetch_one(state.db().read())
            .await
            .unwrap()
    };
    // No token, a wrong token, another visitor's token.
    for form in [
        add.clone(),
        format!("{add}&sessid=00"),
        format!("{add}&sessid={}", sessid(&other)),
    ] {
        assert_eq!(
            post(&state, Some(&me), None, &form).await.status,
            StatusCode::FORBIDDEN,
            "{form}"
        );
    }
    // A page of another site that somehow knows the token.
    let r = post(
        &state,
        Some(&me),
        Some("https://evil.example"),
        &format!("{add}&sessid={s}"),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // No cookie: a fresh visitor gets a new token, the sent one does not match.
    let r = post(&state, None, None, &format!("{add}&sessid={s}")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(count().await, 0);

    // Another visitor's row cannot be changed or deleted.
    post(&state, Some(&me), None, &format!("{add}&sessid={s}")).await;
    let row: i64 = sqlx::query_scalar("SELECT id FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    let so = sessid(&other);
    post(
        &state,
        Some(&other),
        None,
        &format!("BasketRefresh=Y&QUANTITY_{row}=9&DELETE_{row}=Y&sessid={so}"),
    )
    .await;
    let q: i64 = sqlx::query_scalar("SELECT quantity_e4 FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(q, 10_000);
    // A GET with action fields changes nothing.
    let r = send(
        &state,
        Request::get(format!("/catalog/?{add}&sessid={s}"))
            .header("cookie", format!("BYSTREX_SALE_UID={me}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_ne!(r.status, StatusCode::SEE_OTHER);
    let q: i64 = sqlx::query_scalar("SELECT quantity_e4 FROM sale_basket")
        .fetch_one(state.db().read())
        .await
        .unwrap();
    assert_eq!(q, 10_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn promo_code_in_the_basket() {
    use bystrex_db::sale::discount::{self, Discount};
    let (_site, state, drill, _) = shop().await;
    let rule = Discount {
        id: 0,
        name: "promo".into(),
        active: true,
        priority: 1,
        sort: 100,
        last: false,
        action: "percent".into(),
        value: 10 * 10_000,
        to_zero: false,
        max_unit: None,
        min_total: None,
        active_from: None,
        active_to: None,
        coupon_only: true,
    };
    let id = discount::add(state.db(), &rule).await.unwrap();
    discount::add_coupon(state.db(), id, "SL-WEB01-AAAAAAA", "multi", None)
        .await
        .unwrap();
    let me = new_visitor(&state).await;
    let s = sessid(&me);
    post(
        &state,
        Some(&me),
        None,
        &format!("action=ADD2BASKET&id={drill}&sessid={s}"),
    )
    .await;

    // An unknown code: the status word goes to the address, never the code itself.
    let r = post(
        &state,
        Some(&me),
        None,
        &format!("BasketRefresh=Y&coupon=%3Cb%3EX&sessid={s}"),
    )
    .await;
    assert_eq!(
        r.location.as_deref(),
        Some("/catalog/?COUPON_STATUS=not_found")
    );
    let r = post(
        &state,
        Some(&me),
        None,
        &format!("BasketRefresh=Y&coupon=sl-web01-aaaaaaa&sessid={s}"),
    )
    .await;
    assert_eq!(r.location.as_deref(), Some("/catalog/"));
    let body = page(&state, &me).await.body;
    assert!(body.contains("SL-WEB01-AAAAAAA — applied"), "{body}");
    assert!(body.contains("<s>4 990,00"), "{body}");
    // A forged status in the address is not shown.
    let forged = shop::page_at(&state, "/personal/cart/?COUPON_STATUS=%3Cscript%3E", &me)
        .await
        .body;
    assert!(!forged.contains("role=\"alert\""), "{forged}");

    post(
        &state,
        Some(&me),
        None,
        &format!("BasketRefresh=Y&delete_coupon=SL-WEB01-AAAAAAA&sessid={s}"),
    )
    .await;
    let body = page(&state, &me).await.body;
    assert!(
        !body.contains("SL-WEB01") && !body.contains("<s>"),
        "{body}"
    );
}
