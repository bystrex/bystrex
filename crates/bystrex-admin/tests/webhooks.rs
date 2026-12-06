#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Tools → Webhooks": a subscription from the form with the secret shown once;
//! internal and plain-http addresses refused; retry from the delivery log;
//! only main module W with the form token.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use bystrex_db::webhooks::{self, delivery};
use common::{enc, TestSite};
use serde_json::json;

const LIST: &str = "/bitrix/admin/webhooks.php?lang=ru";
const NEW: &str = "/bitrix/admin/webhook_edit.php?lang=ru";

#[tokio::test]
async fn admin_adds_a_webhook_and_retries_a_delivery() {
    let site = TestSite::new().await;
    site.user("admin", &[1]).await;
    let mut admin = site.login("admin").await;
    assert!(
        admin
            .get("/bitrix/admin/")
            .await
            .body
            .contains("webhooks.php"),
        "menu item"
    );

    // Attack: the cloud metadata service, loopback by name, plain http.
    for bad in [
        "https://169.254.169.254/latest/meta-data/",
        "https://localhost/",
        "http://1.1.1.1/",
    ] {
        admin.get(NEW).await;
        let r = admin
            .submit(NEW, &format!("ACTIVE=Y&EVENT_1=Y&URL={}", enc(bad)))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{bad}");
        assert!(r.body.contains("Address:"), "{bad}");
    }
    assert!(webhooks::list(&site.db).await.unwrap().is_empty());

    admin.get(NEW).await;
    let r = admin
        .submit(
            NEW,
            &format!("ACTIVE=Y&EVENT_1=Y&URL={}", enc("https://1.1.1.1/hook")),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let hooks = webhooks::list(&site.db).await.unwrap();
    assert_eq!(hooks.len(), 1);
    assert!(
        r.body.contains(&hooks[0].secret),
        "the secret is shown once"
    );
    assert_eq!(hooks[0].events, "order.paid");
    let edit = admin.get(&format!("{NEW}&ID={}", hooks[0].id)).await;
    assert!(!edit.body.contains(&hooks[0].secret), "and not again");

    // A failed delivery is sent again from the log.
    let id = hooks[0].id;
    delivery::enqueue(&site.db, "order.paid", "order:1", &json!({}), &json!({}))
        .await
        .unwrap();
    let d = delivery::due(&site.db, 1).await.unwrap().remove(0);
    sqlx::query("UPDATE webhook_deliveries SET status = 'failed' WHERE id = ?1")
        .bind(d.id)
        .execute(site.db.write())
        .await
        .unwrap();
    let log = format!("/bitrix/admin/webhook_log.php?lang=ru&ID={id}");
    assert!(admin.get(&log).await.body.contains("failed"));
    let r = admin
        .submit(&log, &format!("row_action=retry:{}", d.id))
        .await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(
        delivery::log(&site.db, id, 1).await.unwrap()[0].status,
        "pending"
    );
}

#[tokio::test]
async fn webhooks_need_main_w_and_the_token() {
    let site = TestSite::new().await;
    site.user("admin", &[1]).await;
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "View".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("main".into(), "R".into())])
        .await
        .unwrap();
    site.user("editor", &[viewers]).await;
    let mut editor = site.login("editor").await;
    assert_eq!(editor.get(LIST).await.status, StatusCode::FORBIDDEN);

    let mut admin = site.login("admin").await;
    admin.get(NEW).await;
    let r = admin
        .post(
            NEW,
            &format!("ACTIVE=Y&EVENT_1=Y&URL={}", enc("https://1.1.1.1/hook")),
        )
        .await;
    assert_ne!(r.status, StatusCode::OK);
    assert!(
        webhooks::list(&site.db).await.unwrap().is_empty(),
        "no token, no webhook"
    );
}
