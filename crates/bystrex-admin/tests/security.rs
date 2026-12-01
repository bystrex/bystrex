#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Settings → Proactive protection": the security panel,
//! the stop list, the intrusion log, login attempt rate and `security` module permissions.

mod common;

use axum::http::StatusCode;
use bystrex_db::{groups, stop_list};
use common::{enc, TestSite, PASSWORD};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test(flavor = "multi_thread")]
async fn proactive_protection_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    admin.peer = Some("198.51.100.20:40000".parse().unwrap());
    let desk = admin.get("/bitrix/admin/").await;
    for item in [
        "Proactive protection",
        "Security panel",
        "Stop list",
        "Intrusion log",
    ] {
        assert!(desk.body.contains(item), "{item}");
    }

    // The panel: development mode and a site without HTTPS need attention.
    let panel = admin.get("/bitrix/admin/security_panel.php").await;
    assert_eq!(panel.status, StatusCode::OK, "{}", panel.body);
    assert!(
        panel.body.contains("Site address over HTTPS"),
        "{}",
        panel.body
    );
    assert!(panel.body.contains("Need attention"), "{}", panel.body);

    // A rule with your own address requires confirmation.
    let edit = "/bitrix/admin/security_stoplist_edit.php?lang=ru";
    admin.get(edit).await;
    let own = [("ACTIVE", "Y"), ("NET", "198.51.100.0/24"), ("save", "Y")];
    let warned = admin.submit(edit, &form(&own)).await;
    assert_eq!(warned.status, StatusCode::OK);
    assert!(
        warned.body.contains("will block you too"),
        "{}",
        warned.body
    );
    assert!(stop_list::list(&site.db).await.unwrap().is_empty());
    let bad = admin
        .submit(
            edit,
            &form(&[("ACTIVE", "Y"), ("NET", "not an address"), ("save", "Y")]),
        )
        .await;
    assert!(
        bad.body.contains("neither an address nor a subnet"),
        "{}",
        bad.body
    );

    // A foreign subnet: saved and effective right away.
    let rule = [
        ("ACTIVE", "Y"),
        ("NET", "203.0.113.0/24"),
        ("NOTE", "password brute force"),
        ("save", "Y"),
    ];
    let saved = admin.submit(edit, &form(&rule)).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let mut blocked = site.client();
    blocked.peer = Some("203.0.113.50:40000".parse().unwrap());
    assert_eq!(
        blocked.get("/bitrix/admin/").await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(blocked.get("/").await.status, StatusCode::FORBIDDEN);
    let log = admin.get("/bitrix/admin/security_log.php").await;
    assert!(log.body.contains("203.0.113.50"), "{}", log.body);

    // Deleting the rule lifts the ban.
    let list = "/bitrix/admin/security_stoplist.php?lang=ru";
    let shown = admin.get(list).await;
    assert!(shown.body.contains("password brute force"));
    let id = stop_list::list(&site.db).await.unwrap()[0].id;
    let deleted = admin.submit(list, &format!("row_action=delete:{id}")).await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER);
    assert_eq!(blocked.get("/").await.status, StatusCode::OK);

    // View (T): the panel and log are visible, the stop list does not change.
    let watchers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Security: view".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, watchers, &[("security".into(), "T".into())])
        .await
        .unwrap();
    site.user("watcher", &[watchers]).await;
    let mut watcher = site.login("watcher").await;
    let seen = watcher.get("/bitrix/admin/security_panel.php").await;
    assert_eq!(seen.status, StatusCode::OK);
    let denied = watcher
        .submit(
            edit,
            &form(&[("ACTIVE", "Y"), ("NET", "192.0.2.1"), ("save", "Y")]),
        )
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn login_attempts_limited_per_address() {
    let site = TestSite::new().await;
    let path = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("login_limit = 20", "login_limit = 3")).unwrap();
    site.state.reload().await.unwrap();
    site.user("admin", &[groups::ADMINS]).await;

    let mut guest = site.client();
    guest.peer = Some("198.51.100.30:40000".parse().unwrap());
    // Different logins: the limit is per address, not per account.
    for n in 0..3 {
        let reply = guest
            .post(
                "/bitrix/admin/",
                &format!("AUTH_FORM=Y&USER_LOGIN=user{n}&USER_PASSWORD=x"),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }
    let right = format!(
        "AUTH_FORM=Y&USER_LOGIN=admin&USER_PASSWORD={}",
        enc(PASSWORD)
    );
    let limited = guest.post("/bitrix/admin/", &right).await;
    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(
        limited.body.contains("from your address"),
        "{}",
        limited.body
    );

    // Another address logs in.
    let mut other = site.client();
    other.peer = Some("198.51.100.31:40000".parse().unwrap());
    let ok = other.post("/bitrix/admin/", &right).await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);
}
