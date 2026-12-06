#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Orders exchange with 1C (`type=sale`): a placed order goes to 1C as
//! CommerceML, the confirmation stops a repeat, a changed order goes again;
//! the buyer's text cannot break the document, the exchange log keeps no
//! buyer data, and the exchange needs the shop rights and the session.

mod common;
mod onec;

use bystrex_core::migrate::Reader;
use bystrex_core::money::Fixed;
use bystrex_db::groups;
use bystrex_db::import::{self, Options};
use bystrex_db::sale::{self, basket, order, order_admin, Buyer};
use common::{repo, TestSite};
use onec::{call, Exchange};

const SALE: &str = "/bitrix/admin/1c_exchange.php?type=sale";

async fn shop_site() -> TestSite {
    let site = onec::site().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("shop = false", "").replacen(
            "catalog = true",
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
    import::run_with(
        &site.db,
        Reader::open(&repo().join("fixtures/catalog.json")).unwrap(),
        opts,
    )
    .await
    .unwrap();
    sale::ensure(&site.db).await.unwrap();
    site
}

async fn place(site: &TestSite, comment: &str) -> i64 {
    let drill: i64 = sqlx::query_scalar("SELECT id FROM elements WHERE xml_id = 't-drill'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let me = basket::guest(&site.db, &format!("hash-{comment}"))
        .await
        .unwrap();
    basket::add(&site.db, me, drill, Fixed::ONE, "")
        .await
        .unwrap()
        .unwrap();
    let buyer = Buyer {
        name: "Test Buyer".into(),
        email: "buyer@example.test".into(),
        phone: "+79990000000".into(),
        comment: comment.into(),
        ..Buyer::default()
    };
    order::place_with(&site.db, me, None, &buyer, None)
        .await
        .unwrap()
        .unwrap()
}

async fn get(site: &TestSite, ex: &Exchange<'_>, mode: &str) -> String {
    let uri = format!("{SALE}&mode={mode}&sessid={}", ex.sessid);
    call(
        site,
        "GET",
        &uri,
        &[("cookie", ex.cookie.clone())],
        Vec::new(),
    )
    .await
    .text
}

#[tokio::test]
async fn orders_go_to_1c_once_and_again_after_a_change() {
    let site = shop_site().await;
    let id = place(&site, "</Комментарий><Документ>").await;
    let ex = Exchange::connect(&site, "1c").await;
    let init = get(&site, &ex, "init").await;
    assert!(init.starts_with("zip=no"), "{init}");

    let xml = get(&site, &ex, "query").await;
    assert!(
        xml.starts_with("<?xml version=\"1.0\" encoding=\"windows-1251\"?>"),
        "{xml}"
    );
    assert_eq!(xml.matches("<Документ>").count(), 1, "{xml}");
    assert!(xml.contains(&format!("<Номер>{id}</Номер>")));
    assert!(xml.contains("<Ид>t-drill</Ид>"), "{xml}");
    assert!(xml.contains("<Наименование>Test Buyer</Наименование>"));
    assert!(xml.contains("&lt;/Комментарий&gt;"));
    // Without the confirmation the same order is offered again.
    assert!(get(&site, &ex, "query")
        .await
        .contains(&format!("<Номер>{id}</Номер>")));
    assert!(get(&site, &ex, "success").await.starts_with("success"));
    assert!(!get(&site, &ex, "query").await.contains("<Документ>"));
    get(&site, &ex, "success").await;

    // A paid order is new for 1C.
    sqlx::query("UPDATE sale_orders SET updated_at = datetime('now', '-1 minute') WHERE id = ?1")
        .bind(id)
        .execute(site.db.write())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE sale_orders SET onec_exported = datetime('now', '-1 minute') WHERE id = ?1",
    )
    .bind(id)
    .execute(site.db.write())
    .await
    .unwrap();
    order_admin::set_paid(&site.db, id, true).await.unwrap();
    let xml = get(&site, &ex, "query").await;
    assert!(
        xml.contains("<Наименование>Заказ оплачен</Наименование><Значение>true</Значение>"),
        "{xml}"
    );

    // The exchange log keeps the size of the export, not the buyer.
    let logged: Vec<String> = sqlx::query_scalar("SELECT message FROM exchange_1c_log")
        .fetch_all(site.db.read())
        .await
        .unwrap();
    assert!(
        logged.iter().any(|m| m.contains("bytes of orders")),
        "{logged:?}"
    );
    let logged: Vec<String> = sqlx::query_scalar("SELECT message FROM exchange_1c_log")
        .fetch_all(site.db.read())
        .await
        .unwrap_or_default();
    assert!(
        logged.iter().all(|m| !m.contains("buyer@example.test")),
        "{logged:?}"
    );
}

#[tokio::test]
async fn sale_exchange_needs_shop_rights_and_session() {
    let site = shop_site().await;
    place(&site, "x").await;
    // No session: refused.
    let r = call(&site, "GET", &format!("{SALE}&mode=query"), &[], Vec::new()).await;
    assert!(r.text.starts_with("failure"), "{}", r.text);
    assert!(!r.text.contains("<Документ>"));
    // A catalog manager without the shop rights gets no orders.
    let group = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Catalog".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(
        &site.db,
        group,
        &[("main".into(), "R".into()), ("catalog".into(), "W".into())],
    )
    .await
    .unwrap();
    site.user("cat", &[group]).await;
    let ex = Exchange::connect(&site, "cat").await;
    let xml = get(&site, &ex, "query").await;
    assert!(
        xml.starts_with("failure") && !xml.contains("<Документ>"),
        "{xml}"
    );
}
