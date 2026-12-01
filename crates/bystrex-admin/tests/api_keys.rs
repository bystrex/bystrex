#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Tools → REST API keys": a key is issued in the admin and shown once,
//! revoked and deleted there too; main module W is required.

mod common;

use axum::http::StatusCode;
use bystrex_db::{api_keys, groups};
use common::{enc, TestSite};

const LIST: &str = "/bitrix/admin/rest_keys.php?lang=ru";
const NEW: &str = "/bitrix/admin/rest_key_edit.php?lang=ru";

#[tokio::test(flavor = "multi_thread")]
async fn keys_issued_shown_once_and_revoked() {
    let site = TestSite::new().await;
    let admin_id = site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("REST API keys"), "{}", desk.body);

    admin.get(NEW).await;
    let missing = admin.submit(NEW, "NAME=x&USER_LOGIN=nobody").await;
    assert!(
        missing.body.contains("does not exist or is not active"),
        "{}",
        missing.body
    );

    let issued = admin
        .submit(NEW, &format!("NAME={}&USER_LOGIN=admin", enc("Mobile app")))
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.body);
    assert!(issued.body.contains("shown only once"));
    let start = issued.body.find("bx_").unwrap();
    let key: String = issued.body[start..].chars().take(43).collect();
    assert!(key[3..].chars().all(|c| c.is_ascii_hexdigit()), "{key}");
    assert_eq!(
        api_keys::authenticate(&site.db, &key).await.unwrap(),
        Some(admin_id)
    );

    // The list shows only the start of the key.
    let list = admin.get(LIST).await;
    assert!(list.body.contains("Mobile app"), "{}", list.body);
    assert!(list.body.contains(&key[..10]) && !list.body.contains(&key));

    let id = api_keys::list(&site.db, None).await.unwrap()[0].id;
    let off = admin.submit(LIST, &format!("row_action=off:{id}")).await;
    assert_eq!(off.status, StatusCode::SEE_OTHER);
    assert_eq!(api_keys::authenticate(&site.db, &key).await.unwrap(), None);
    admin.submit(LIST, &format!("row_action=delete:{id}")).await;
    assert!(api_keys::list(&site.db, None).await.unwrap().is_empty());

    // Without W on the main module there is no access.
    site.user("someone", &[]).await;
    let mut someone = site.login_any("someone").await;
    assert_eq!(someone.get(LIST).await.status, StatusCode::FORBIDDEN);
}
