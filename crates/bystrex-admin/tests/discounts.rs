#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Store → Marketing → Basket rules" and their coupons: a rule from the form,
//! refused values, coupons by code and generated; rights R / W and the form token.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use bystrex_db::sale::{self, discount};
use common::TestSite;

const LIST: &str = "/bitrix/admin/sale_discount.php?lang=ru";
const NEW: &str = "/bitrix/admin/sale_discount_edit.php?lang=ru";

async fn shop_site() -> TestSite {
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
    sale::ensure(&site.db).await.unwrap();
    site.user("admin", &[1]).await;
    site
}

const RULE: &str = "NAME=Winter&ACTIVE=Y&PRIORITY=1&SORT=100&ACTION=percent&VALUE=7.5\
                    &MIN_TOTAL=1000.00&ACTIVE_FROM=2026-12-01&ACTIVE_TO=&MAX_UNIT=";

#[tokio::test]
async fn admin_edits_rules_and_coupons() {
    let site = shop_site().await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("sale_discount.php"), "menu item");

    admin.get(NEW).await;
    let saved = admin.submit(NEW, RULE).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let rules = discount::list(&site.db).await.unwrap();
    assert_eq!(rules.len(), 1);
    let rule = &rules[0];
    assert_eq!((rule.value, rule.min_total), (75_000, Some(100_000)));
    assert_eq!(rule.active_from.as_deref(), Some("2026-12-01"));

    // Refused values keep the form and write nothing.
    admin.get(NEW).await;
    for bad in [
        "NAME=&ACTION=percent&VALUE=5&PRIORITY=1&SORT=1",
        "NAME=X&ACTION=percent&VALUE=150&PRIORITY=1&SORT=1",
        "NAME=X&ACTION=drop_table&VALUE=1&PRIORITY=1&SORT=1",
        "NAME=X&ACTION=per_unit&VALUE=-5&PRIORITY=1&SORT=1",
        "NAME=X&ACTION=percent&VALUE=5&PRIORITY=1&SORT=1&ACTIVE_FROM=tomorrow",
    ] {
        let r = admin.submit(NEW, bad).await;
        assert_eq!(r.status, StatusCode::OK, "{bad}");
    }
    assert_eq!(discount::list(&site.db).await.unwrap().len(), 1);

    let coupons = format!(
        "/bitrix/admin/sale_discount_coupons.php?lang=ru&DISCOUNT_ID={}",
        rule.id
    );
    let add = format!(
        "/bitrix/admin/sale_discount_coupon_edit.php?lang=ru&DISCOUNT_ID={}",
        rule.id
    );
    admin.get(&add).await;
    let r = admin
        .submit(&add, "COUPON=winter-1&TYPE=multi&MAX_USE=5")
        .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    admin.get(&add).await;
    let r = admin.submit(&add, "COUPON=&TYPE=order&MAX_USE=").await;
    assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
    // A taken code, a code with markup and a bad type are refused.
    for bad in [
        "COUPON=WINTER-1&TYPE=order",
        "COUPON=%3Cscript%3E&TYPE=order",
        "COUPON=X&TYPE=all",
    ] {
        admin.get(&add).await;
        assert_eq!(
            admin.submit(&add, bad).await.status,
            StatusCode::OK,
            "{bad}"
        );
    }
    let list = discount::coupons_of(&site.db, rule.id).await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (list[0].coupon.as_str(), list[0].max_use),
        ("WINTER-1", Some(5))
    );
    assert!(list[1].coupon.starts_with("SL-"));
    let page = admin.get(&coupons).await;
    assert!(page.body.contains("WINTER-1"), "{}", page.body);

    let r = admin
        .submit(&coupons, &format!("row_action=delete:{}", list[0].id))
        .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(
        discount::coupons_of(&site.db, rule.id).await.unwrap().len(),
        1
    );

    admin.get(LIST).await;
    let r = admin
        .submit(LIST, &format!("row_action=delete:{}", rule.id))
        .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert!(discount::list(&site.db).await.unwrap().is_empty());
}

#[tokio::test]
async fn rule_pages_need_rights_token_and_shop() {
    let site = shop_site().await;
    let mut admin = site.login("admin").await;
    admin.get(NEW).await;
    let forged = admin.post(NEW, RULE).await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(discount::list(&site.db).await.unwrap().is_empty());

    let readers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Shop: read".into(),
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
        &[("main".into(), "R".into()), ("sale".into(), "U".into())],
    )
    .await
    .unwrap();
    site.user("reader", &[readers]).await;
    let mut reader = site.login("reader").await;
    assert_eq!(reader.get(LIST).await.status, StatusCode::OK);
    reader.get(NEW).await;
    assert_eq!(reader.submit(NEW, RULE).await.status, StatusCode::FORBIDDEN);
    assert!(discount::list(&site.db).await.unwrap().is_empty());

    site.user("nobody", &[]).await;
    let mut nobody = site.login_any("nobody").await;
    assert_eq!(nobody.get(LIST).await.status, StatusCode::FORBIDDEN);

    let plain = TestSite::new().await;
    plain.user("admin", &[1]).await;
    let mut admin = plain.login("admin").await;
    assert_eq!(admin.get(LIST).await.status, StatusCode::NOT_FOUND);
}
