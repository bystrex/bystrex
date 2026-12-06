#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Store → Orders": the list with a filter, the order card, payment and
//! cancellation; permissions R / U, the form token, and no section without "Shop".

mod common;

use axum::http::StatusCode;
use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::groups;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::{self, basket, order, order_admin, Buyer};
use common::{repo, TestSite};

const LIST: &str = "/bitrix/admin/sale_order.php?lang=ru";

async fn shop_site() -> (TestSite, i64) {
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("shop = false", "").replacen(
            "catalog = false",
            "catalog = true\nshop = true",
            1,
        ),
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let opts = Options {
        catalog: true,
        exchange_codes: false,
    };
    let reader = Reader::open(&repo().join("fixtures/catalog.json")).unwrap();
    import::run_with(&site.db, reader, opts).await.unwrap();
    sale::ensure(&site.db).await.unwrap();
    let drill: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = 't-drill'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let me = basket::guest(&site.db, "hash-a").await.unwrap();
    basket::add(&site.db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let buyer = Buyer {
        name: "<b>Test Buyer</b>".into(),
        email: "buyer@example.test".into(),
        ..Buyer::default()
    };
    let id = order::place(&site.db, me, None, &buyer)
        .await
        .unwrap()
        .unwrap();
    site.user("admin", &[1]).await;
    (site, id)
}

#[tokio::test]
async fn admin_sees_and_processes_orders() {
    let (site, id) = shop_site().await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("sale_order.php"), "\"Orders\" menu item");

    let list = admin.get(LIST).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body.contains("buyer@example.test"), "{}", list.body);
    // Buyer input is shown as text.
    assert!(list.body.contains("&lt;b&gt;Test Buyer"), "{}", list.body);
    assert!(!list.body.contains("<b>Test Buyer"));
    let none = admin.get(&format!("{LIST}&filter_buyer=nobody")).await;
    assert!(!none.body.contains("buyer@example.test"));

    let card = admin
        .get(&format!(
            "/bitrix/admin/sale_order_view.php?lang=ru&ID={id}"
        ))
        .await;
    assert_eq!(card.status, StatusCode::OK);
    assert!(
        card.body.contains("Drill") && !card.body.contains("name=\"save\""),
        "{}",
        card.body
    );

    let paid = admin.submit(LIST, &format!("row_action=paid:{id}")).await;
    assert_eq!(paid.status, StatusCode::SEE_OTHER, "{}", paid.body);
    assert!(order_admin::get(&site.db, id).await.unwrap().unwrap().paid);
    // A paid order is not canceled: the list shows why.
    admin.get(LIST).await;
    let cancel = admin.submit(LIST, &format!("row_action=cancel:{id}")).await;
    assert_eq!(cancel.status, StatusCode::OK);
    assert!(cancel.body.contains("was not changed"), "{}", cancel.body);
    assert!(
        !order_admin::get(&site.db, id)
            .await
            .unwrap()
            .unwrap()
            .canceled
    );
}

#[tokio::test]
async fn order_pages_need_rights_token_and_shop() {
    let (site, id) = shop_site().await;
    // Without the form token nothing changes.
    let mut admin = site.login("admin").await;
    admin.get(LIST).await;
    let forged = admin.post(LIST, &format!("row_action=paid:{id}")).await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(!order_admin::get(&site.db, id).await.unwrap().unwrap().paid);

    // "View orders": the list is open, processing is not.
    let readers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Orders: read".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(
        &site.db,
        readers,
        &[("main".into(), "R".into()), ("sale".into(), "R".into())],
    )
    .await
    .unwrap();
    site.user("reader", &[readers]).await;
    let mut reader = site.login("reader").await;
    let list = reader.get(LIST).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.body.contains("paid:"), "no processing actions");
    let pay = reader.submit(LIST, &format!("row_action=paid:{id}")).await;
    assert_eq!(pay.status, StatusCode::FORBIDDEN);
    assert!(!order_admin::get(&site.db, id).await.unwrap().unwrap().paid);

    // No permission: closed.
    site.user("nobody", &[]).await;
    let mut nobody = site.login_any("nobody").await;
    assert_eq!(nobody.get(LIST).await.status, StatusCode::FORBIDDEN);

    // Without "Shop" there is no section.
    let plain = TestSite::new().await;
    plain.user("admin", &[1]).await;
    let mut admin = plain.login("admin").await;
    assert_eq!(admin.get(LIST).await.status, StatusCode::NOT_FOUND);
    assert!(!admin
        .get("/bitrix/admin/")
        .await
        .body
        .contains("sale_order.php"));
}
