#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Backup" (`dump.php`): a database backup is created, downloaded and
//! deleted from the admin; without full access to the main module there is no page.

mod common;

use axum::http::StatusCode;
use bystrex_db::{backup, groups};
use common::TestSite;

#[tokio::test(flavor = "multi_thread")]
async fn backup_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Backup"), "{}", desk.body);

    let list = "/bitrix/admin/dump.php?lang=ru";
    let empty = admin.get(list).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    assert!(empty.body.contains("Create backup"));

    let new = "/bitrix/admin/dump.php?lang=ru&new=Y";
    let form = admin.get(new).await;
    assert!(form.body.contains("New backup"), "{}", form.body);
    let created = admin.submit(new, "save=Y").await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.body);
    let copies = backup::list(site.root());
    assert_eq!(copies.len(), 1);
    let name = copies[0].name.clone();
    assert!(name.starts_with("bystrex-") && copies[0].size > 0);

    let shown = admin.get(created.location.as_deref().unwrap()).await;
    assert!(shown.body.contains(&name), "{}", shown.body);
    assert!(shown.body.contains("To restore"), "{}", shown.body);

    // Download serves an SQLite file; foreign names and paths give 404.
    let file = admin
        .get(&format!("/bitrix/admin/dump.php?lang=ru&download={name}"))
        .await;
    assert_eq!(file.status, StatusCode::OK);
    assert!(file.body.starts_with("SQLite format 3"));
    let outside = admin
        .get("/bitrix/admin/dump.php?lang=ru&download=..%2Fbystrex.db")
        .await;
    assert_eq!(outside.status, StatusCode::NOT_FOUND);

    // The backup opens as a database: it has the admin user.
    let copy = bystrex_db::Db::open_read_only(&backup::dir(site.root()).join(&name))
        .await
        .unwrap();
    let logins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE login = 'admin'")
        .fetch_one(copy.read())
        .await
        .unwrap();
    assert_eq!(logins, 1);
    copy.close().await;

    admin.get(list).await;
    let deleted = admin
        .submit(list, &format!("row_action=delete:{name}"))
        .await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER, "{}", deleted.body);
    assert!(backup::list(site.root()).is_empty());

    // "View" permission on the main module: the page is closed.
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
    site.user("viewer", &[viewers]).await;
    let mut viewer = site.login("viewer").await;
    assert_eq!(viewer.get(list).await.status, StatusCode::FORBIDDEN);
    let desk = viewer.get("/bitrix/admin/").await;
    assert!(!desk.body.contains("Backup"));
}
