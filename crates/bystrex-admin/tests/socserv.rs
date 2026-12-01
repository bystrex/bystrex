#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Login through external services: setup in
//! the admin, buttons on the site, a full OAuth 2.0 exchange with a local mock server,
//! registration, repeated login, linking to the logged-in user and bans.

mod common;
mod socserv_mock;

use std::collections::BTreeMap;

use axum::http::StatusCode;
use bystrex_db::groups;
use common::{enc, TestSite};
use socserv_mock::{provider, Browser};

const SETTINGS: &str = "/bitrix/admin/settings.php?mid=socialservices&lang=ru";

async fn users_with(site: &TestSite, login: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE login = ?1")
        .bind(login)
        .fetch_one(site.db.read())
        .await
        .unwrap()
}

fn settings_form(base: &str, token_url: &str, register: bool) -> String {
    let mut pairs = vec![
        ("ON_OAuth2", "Y".to_owned()),
        ("SORT_OAuth2", "10".into()),
        ("oauth2_client_id", "bx-client".into()),
        ("oauth2_client_secret", "bx-secret".into()),
        ("oauth2_authorize_url", format!("{base}/auth")),
        ("oauth2_token_url", token_url.into()),
        ("oauth2_userinfo_url", format!("{base}/me")),
        ("oauth2_scope", "openid email".into()),
        ("group_deny_auth[]", groups::ADMINS.to_string()),
    ];
    if register {
        pairs.push(("allow_registration", "Y".into()));
    }
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_with_oauth2() {
    let base = provider().await;
    let site = TestSite::new().await;
    let admin_id = site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;

    // Settings: the menu item, the address check, the secret apart from the settings.
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Social services"), "{}", desk.body);
    let form = admin.get(SETTINGS).await;
    assert!(form.body.contains("Custom OAuth 2.0 server") && form.body.contains("Sign-in"));
    let bad = admin
        .submit(
            SETTINGS,
            &settings_form(&base, "http://evil.example/token", true),
        )
        .await;
    assert_eq!(bad.status, StatusCode::OK);
    assert!(bad.body.contains("address is required"), "{}", bad.body);
    let saved = admin
        .submit(
            SETTINGS,
            &settings_form(&base, &format!("{base}/token"), true),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let plain =
        std::fs::read_to_string(site.root().join("settings/modules/socialservices.toml")).unwrap();
    assert!(
        plain.contains("OAuth2") && !plain.contains("bx-secret"),
        "{plain}"
    );
    let secret =
        std::fs::read_to_string(site.root().join("data/secrets/socialservices.toml")).unwrap();
    assert!(secret.contains("bx-secret"));

    // The button on the site: the bitrix:socserv.auth.form block.
    std::fs::write(
        site.root().join("pages/login.html"),
        "---\ntitle: Sign in\n---\n{{ block(\"bitrix:socserv.auth.form\") }}",
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let mut guest = Browser {
        state: site.state.clone(),
        jar: BTreeMap::new(),
    };
    let page = guest.get("/login/").await;
    assert!(
        page.body.contains("Custom OAuth 2.0 server"),
        "{}",
        page.body
    );
    assert!(
        page.body
            .contains("/bitrix/tools/oauth/oauth2.php?backurl=%2Flogin%2F"),
        "{}",
        page.body
    );

    // A forged state: error 1 and a message on the page.
    let start = guest
        .get("/bitrix/tools/oauth/oauth2.php?backurl=%2Flogin%2F")
        .await;
    assert!(guest.jar.contains_key("BX_SOCSERV"), "{:?}", start.location);
    let forged = guest
        .get("/bitrix/tools/oauth/oauth2.php?code=good-u1&state=forged")
        .await;
    assert_eq!(
        forged.location,
        "/login/?auth_service_id=OAuth2&auth_service_error=1"
    );
    let shown = guest.get(&forged.location).await;
    assert!(shown.body.contains("Could not sign in"), "{}", shown.body);

    // The first login is registration: login OAUTH_<sub>, EXTERNAL_AUTH_ID = socservices.
    let first = guest.sign_in(&base, "u1").await;
    assert_eq!(first.status, StatusCode::FOUND);
    assert_eq!(first.location, "/login/");
    assert!(guest.jar.contains_key("BYSTREX_ADMIN") && !guest.jar.contains_key("BX_SOCSERV"));
    let (ext, xml, email): (String, String, String) = sqlx::query_as(
        "SELECT external_auth_id, xml_id, email FROM users WHERE login = 'OAUTH_u1'",
    )
    .fetch_one(site.db.read())
    .await
    .unwrap();
    assert_eq!(
        (ext.as_str(), xml.as_str(), email.as_str()),
        ("socservices", "u1", "u1@example.com")
    );

    // A repeated login is the same user.
    let mut again = Browser {
        state: site.state.clone(),
        jar: BTreeMap::new(),
    };
    assert_eq!(again.sign_in(&base, "u1").await.location, "/login/");
    assert_eq!(users_with(&site, "OAUTH_u1").await, 1);

    // A logged-in administrator links the service to themselves; another user's link cannot be taken.
    let mut own = Browser {
        state: site.state.clone(),
        jar: BTreeMap::new(),
    };
    own.jar.insert(
        "BYSTREX_ADMIN".into(),
        admin
            .cookie
            .clone()
            .unwrap()
            .split_once('=')
            .unwrap()
            .1
            .into(),
    );
    assert_eq!(own.sign_in(&base, "u3").await.location, "/login/");
    let links = bystrex_db::socserv::for_user(&site.db, admin_id)
        .await
        .unwrap();
    assert_eq!(links.len(), 1);
    assert!(links[0].can_delete);
    let stolen = own.sign_in(&base, "u1").await;
    assert!(
        stolen.location.ends_with("auth_service_error=1"),
        "{}",
        stolen.location
    );

    // Attack: a long-open (possibly stolen) session does not link a new
    // service, otherwise it would become a permanent passwordless login.
    sqlx::query("UPDATE sessions SET created_at = datetime('now', '-1 hour')")
        .execute(site.db.write())
        .await
        .unwrap();
    let late = own.sign_in(&base, "u4").await;
    assert!(
        late.location.ends_with("auth_service_error=2"),
        "{}",
        late.location
    );
    assert_eq!(
        bystrex_db::socserv::for_user(&site.db, admin_id)
            .await
            .unwrap()
            .len(),
        1
    );

    // Login through services is banned for administrators (group_deny_auth).
    let mut other = Browser {
        state: site.state.clone(),
        jar: BTreeMap::new(),
    };
    let denied = other.sign_in(&base, "u3").await;
    assert!(
        denied.location.ends_with("auth_service_error=1"),
        "{}",
        denied.location
    );
    assert!(!other.jar.contains_key("BYSTREX_ADMIN"));

    // Registration is off: a new user gets error 2.
    admin.get(SETTINGS).await;
    let off = admin
        .submit(
            SETTINGS,
            &settings_form(&base, &format!("{base}/token"), false),
        )
        .await;
    assert_eq!(off.status, StatusCode::SEE_OTHER, "{}", off.body);
    let mut late = Browser {
        state: site.state.clone(),
        jar: BTreeMap::new(),
    };
    let refused = late.sign_in(&base, "u2").await;
    assert!(
        refused.location.ends_with("auth_service_error=2"),
        "{}",
        refused.location
    );
    assert_eq!(users_with(&site, "OAUTH_u2").await, 0);

    // The log has one registration; a service that is not enabled does not respond.
    let log: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM event_log WHERE action = 'socserv.register'")
            .fetch_one(site.db.read())
            .await
            .unwrap();
    assert_eq!(log, 1);
    assert_eq!(
        late.get("/bitrix/tools/oauth/yandex.php").await.status,
        StatusCode::NOT_FOUND
    );

    // The link is visible in the user form; the administrator removes it.
    let edit = format!("/bitrix/admin/user_edit.php?ID={admin_id}");
    let card = admin.get(&edit).await;
    let key = format!("SOCSERV_DEL_{}", links[0].id);
    assert!(
        card.body.contains("Social services") && card.body.contains(&key),
        "{}",
        card.body
    );
    let unlinked = admin
        .submit(
            &edit,
            &format!(
                "LOGIN=admin&EMAIL=admin%40example.com&ACTIVE=Y&GROUP_ID%5B%5D={}&{key}=Y&save=Y",
                groups::ADMINS
            ),
        )
        .await;
    assert_eq!(unlinked.status, StatusCode::SEE_OTHER, "{}", unlinked.body);
    assert!(bystrex_db::socserv::for_user(&site.db, admin_id)
        .await
        .unwrap()
        .is_empty());
    // The original link of a user registered through the service cannot be removed.
    let u1: i64 = sqlx::query_scalar("SELECT id FROM users WHERE login = 'OAUTH_u1'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let card = admin
        .get(&format!("/bitrix/admin/user_edit.php?ID={u1}"))
        .await;
    assert!(
        card.body.contains("original") && !card.body.contains("SOCSERV_DEL_"),
        "{}",
        card.body
    );
}
