#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Login, logout, the form token and section permissions.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups::{self, GroupInput};
use common::{enc, TestSite, PASSWORD};

#[tokio::test]
async fn login_form_wrong_password_then_success() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut client = site.client();

    let form = client
        .get("/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3")
        .await;
    assert_eq!(form.status, StatusCode::OK);
    assert!(form.body.contains("name=\"USER_LOGIN\""), "{}", form.body);

    let wrong = client
        .post(
            "/bitrix/admin/",
            "AUTH_FORM=Y&USER_LOGIN=editor&USER_PASSWORD=nope",
        )
        .await;
    assert_eq!(wrong.status, StatusCode::OK);
    assert!(wrong.body.contains("Wrong login or password."));
    assert!(client.cookie.is_none());

    let unknown = client
        .post(
            "/bitrix/admin/",
            &format!(
                "AUTH_FORM=Y&USER_LOGIN=ghost&USER_PASSWORD={}",
                enc(PASSWORD)
            ),
        )
        .await;
    assert!(unknown.body.contains("Wrong login or password."));

    let ok = client
        .post(
            "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3",
            &format!(
                "AUTH_FORM=Y&USER_LOGIN=EDITOR&USER_PASSWORD={}",
                enc(PASSWORD)
            ),
        )
        .await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER);
    assert_eq!(
        ok.location.as_deref(),
        Some("/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3")
    );
    let cookie = ok.set_cookie.unwrap();
    assert!(cookie.starts_with("BYSTREX_ADMIN="));
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));

    let desk = client.get("/bitrix/admin/").await;
    assert_eq!(desk.status, StatusCode::OK);
    assert!(desk.body.contains("Desktop"));
    // Strict CSP: a script injected into an admin page will not run.
    let csp = desk.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("script-src 'self'"), "{csp}");
    assert!(!csp.contains("unsafe-inline"), "{csp}");
    assert_eq!(desk.headers["cache-control"], "no-store");

    // Logout closes the session: the old cookie no longer lets in.
    let old = client.cookie.clone();
    // A logout link without the session token (an image on a foreign page) does not log out.
    let forged = client.get("/bitrix/admin/?logout=yes").await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(client.get("/bitrix/admin/").await.body.contains("Desktop"));
    let link = desk.body.split("logout=yes&amp;sessid=").nth(1).unwrap();
    let sessid = &link[..link.find('"').unwrap()];
    assert!(!sessid.is_empty());
    let out = client
        .get(&format!("/bitrix/admin/?logout=yes&sessid={sessid}"))
        .await;
    assert_eq!(out.status, StatusCode::SEE_OTHER);
    assert!(client.cookie.is_none());
    client.cookie = old;
    let again = client.get("/bitrix/admin/").await;
    assert!(again.body.contains("name=\"USER_LOGIN\""));
}

#[tokio::test]
async fn repeated_failures_throttle_login() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut client = site.client();
    for _ in 0..10 {
        client
            .post(
                "/bitrix/admin/",
                "AUTH_FORM=Y&USER_LOGIN=editor&USER_PASSWORD=bad",
            )
            .await;
    }
    let blocked = client
        .post(
            "/bitrix/admin/",
            &format!(
                "AUTH_FORM=Y&USER_LOGIN=editor&USER_PASSWORD={}",
                enc(PASSWORD)
            ),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(client.cookie.is_none());
}

#[tokio::test]
async fn post_without_form_token_is_rejected() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut client = site.login("editor").await;
    let reply = client
        .post(
            "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3",
            "row_action=delete:102",
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    let still = client
        .get("/bitrix/admin/iblock_element_edit.php?IBLOCK_ID=3&ID=102")
        .await;
    assert!(still.body.contains("New office opening"));
}

#[tokio::test]
async fn admin_menu_has_sections_of_content_site() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut client = site.login("editor").await;
    let desk = client.get("/bitrix/admin/").await;
    let heads: Vec<&str> = desk
        .body
        .match_indices("class=\"bx-menu-head\"")
        .map(|(i, _)| {
            let rest = &desk.body[i..];
            let text = &rest[rest.find('>').unwrap() + 1..];
            &text[..text.find('<').unwrap()]
        })
        .collect();
    // "Marketplace" is always there for the administrator: it holds "Installed solutions";
    // "Services" holds web forms.
    assert_eq!(
        heads,
        ["Desktop", "Content", "Services", "Marketplace", "Settings"]
    );
    for item in ["News", "Services", "User list", "User groups", "Event log"] {
        assert!(desk.body.contains(item), "{item}");
    }
}

#[tokio::test]
async fn user_without_rights_cannot_enter() {
    let site = TestSite::new().await;
    site.user("visitor", &[]).await;
    let mut client = site.login_any("visitor").await;
    let reply = client.get("/bitrix/admin/").await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(reply.body.contains("no access"));
}

#[tokio::test]
async fn iblock_rights_limit_menu_and_writes() {
    let site = TestSite::new().await;
    let group = groups::save(
        &site.db,
        None,
        &GroupInput {
            name: "News editors".into(),
            active: true,
            sort: 100,
            ..GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_iblock_rights(&site.db, 3, &[(group, "S".into())])
        .await
        .unwrap();
    site.user("reader", &[group]).await;
    let mut client = site.login("reader").await;

    let desk = client.get("/bitrix/admin/").await;
    assert!(desk.body.contains("News"));
    assert!(!desk.body.contains("Services"));
    assert!(!desk.body.contains("User list"));
    assert!(desk.body.contains("My profile"));

    let list = client
        .get("/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3")
        .await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(!list.body.contains("Add element"));
    assert_eq!(
        client
            .get("/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=7")
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client.get("/bitrix/admin/user_admin.php").await.status,
        StatusCode::FORBIDDEN
    );

    let delete = client
        .submit(
            "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3",
            "row_action=delete:102",
        )
        .await;
    assert_eq!(delete.status, StatusCode::FORBIDDEN);

    // The "Edit" permission allows writing.
    groups::set_iblock_rights(&site.db, 3, &[(group, "W".into())])
        .await
        .unwrap();
    client
        .get("/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3")
        .await;
    let delete = client
        .submit(
            "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3",
            "row_action=delete:102",
        )
        .await;
    assert_eq!(delete.status, StatusCode::SEE_OTHER);
}

/// Attack: guessing the password of someone else's login does not lock out the owner. A browser
/// they have already logged in from passes the login lockout; a forged or
/// foreign browser token does not, and a known browser has its own failure counter.
#[tokio::test]
async fn lockout_does_not_lock_out_owner() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let good = format!(
        "AUTH_FORM=Y&USER_LOGIN=editor&USER_PASSWORD={}",
        enc(PASSWORD)
    );
    let bad = "AUTH_FORM=Y&USER_LOGIN=editor&USER_PASSWORD=bad";

    let mut owner = site.client();
    let first = owner.post("/bitrix/admin/", &good).await;
    assert_eq!(first.status, StatusCode::SEE_OTHER);
    let device = first
        .headers
        .get_all("set-cookie")
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|c| c.starts_with("BYSTREX_DEVICE="))
        .expect("browser cookie");
    assert!(
        device.contains("HttpOnly") && device.contains("SameSite=Strict"),
        "{device}"
    );
    assert!(device.contains("Path=/bitrix/admin/"), "{device}");
    let device = device.split(';').next().unwrap().to_owned();

    let mut attacker = site.client();
    for _ in 0..10 {
        attacker.post("/bitrix/admin/", bad).await;
    }
    let blocked = attacker.post("/bitrix/admin/", &good).await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);

    // A forged browser token does not lift the lockout.
    let mut forged = site.client();
    forged.cookie = Some(format!("BYSTREX_DEVICE={}", "ab".repeat(32)));
    let refused = forged.post("/bitrix/admin/", &good).await;
    assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);

    let mut back = site.client();
    back.cookie = Some(device.clone());
    let ok = back.post("/bitrix/admin/", &good).await;
    assert_eq!(ok.status, StatusCode::SEE_OTHER, "{}", ok.body);

    // A stolen browser token does not allow unlimited guessing.
    let mut thief = site.client();
    for _ in 0..10 {
        thief.cookie = Some(device.clone());
        thief.post("/bitrix/admin/", bad).await;
    }
    thief.cookie = Some(device);
    let stopped = thief.post("/bitrix/admin/", &good).await;
    assert_eq!(stopped.status, StatusCode::TOO_MANY_REQUESTS);
}
