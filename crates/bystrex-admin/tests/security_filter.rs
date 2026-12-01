#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The proactive filter: attacks in forms, the address, JSON and cookies are neutralized,
//! attempts go to the intrusion log, the attacker's address goes to the stop list;
//! settings, exceptions and the bypass permission come from the admin.

mod common;

use axum::http::StatusCode;
use bystrex_db::security_filter::{self, FilterSettings};
use bystrex_db::{event_log, forms, groups, stop_list};
use common::{enc, Client, TestSite};

const PAGE: &str = "/bitrix/admin/security_filter.php?lang=ru";
const ATTACKER: &str = "203.0.113.66:5555";

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

async fn site_with_form() -> TestSite {
    let site = TestSite::new().await;
    std::fs::write(
        site.root().join("pages/contact.html"),
        "---\ntitle: Contact\n---\n{{ block(\"bx:form\", name=\"feedback\") }}",
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site
}

async fn send_feedback(client: &mut Client, message: &str) -> StatusCode {
    let body = form(&[
        ("WEB_FORM_ID", "feedback"),
        ("NAME", "John"),
        ("EMAIL", "ivan@example.com"),
        ("MESSAGE", message),
    ]);
    client.post("/contact/", &body).await.status
}

async fn last_message(site: &TestSite) -> String {
    let row = forms::list(&site.db, "feedback", 1, 0)
        .await
        .unwrap()
        .remove(0);
    let data: serde_json::Value = serde_json::from_str(&row.data).unwrap();
    data["MESSAGE"].as_str().unwrap_or_default().to_owned()
}

async fn journal(site: &TestSite) -> Vec<(String, String)> {
    event_log::recent_in(&site.db, Some("security"), 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.action, r.description))
        .collect()
}

async fn set(site: &TestSite, change: impl FnOnce(&mut FilterSettings)) {
    let mut s = security_filter::get(&site.db).await.unwrap();
    change(&mut s);
    security_filter::save(&site.db, &s).await.unwrap();
    site.state.reload_filter().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attacks_in_a_public_form_are_neutralized_and_logged() {
    let site = site_with_form().await;
    let mut visitor = site.client();
    visitor.peer = Some(ATTACKER.parse().unwrap());

    let sent = send_feedback(
        &mut visitor,
        "<script>document.location='//evil.example'</script>",
    )
    .await;
    assert_eq!(sent, StatusCode::SEE_OTHER);
    assert_eq!(
        last_message(&site).await,
        "<scr ipt>document.location='//evil.example'</scr ipt>"
    );
    send_feedback(
        &mut visitor,
        "1' UNION SELECT login, password FROM users --",
    )
    .await;
    assert_eq!(
        last_message(&site).await,
        "1' UNION SEL ECT login, password FROM users --"
    );

    // Plain text does not change.
    send_feedback(&mut visitor, "Hello! I need 2 or 3 pieces, select size L.").await;
    assert_eq!(
        last_message(&site).await,
        "Hello! I need 2 or 3 pieces, select size L."
    );

    let log = journal(&site).await;
    assert!(
        log.iter()
            .any(|(a, d)| a == "filter.xss" && d.contains("POST[MESSAGE]")),
        "{log:?}"
    );
    assert!(log.iter().any(|(a, _)| a == "filter.sql"), "{log:?}");
    // The address does not go to the stop list until that is enabled.
    assert!(stop_list::list(&site.db).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn clear_keep_and_stop_list() {
    let site = site_with_form().await;
    let mut visitor = site.client();
    visitor.peer = Some(ATTACKER.parse().unwrap());

    // "Clear": the message becomes empty, and the required field fails
    // form validation, so the result is not saved.
    set(&site, |s| s.action = "clear".into()).await;
    send_feedback(&mut visitor, "<img src=x onerror=alert(1)>").await;
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), 0);
    assert!(journal(&site).await.iter().any(|(a, _)| a == "filter.xss"));

    set(&site, |s| s.action = "none".into()).await;
    send_feedback(&mut visitor, "../../etc/passwd").await;
    assert_eq!(last_message(&site).await, "../../etc/passwd");
    assert!(journal(&site).await.iter().any(|(a, _)| a == "filter.php"));

    // Stop list: a request with an attack gets 403, the address is closed for later requests too.
    set(&site, |s| {
        s.action = "filter".into();
        s.stop = true;
        s.duration = 15;
    })
    .await;
    let before = forms::count(&site.db, "feedback").await.unwrap();
    assert_eq!(
        send_feedback(&mut visitor, "1; DROP TABLE users").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(forms::count(&site.db, "feedback").await.unwrap(), before);
    let rules = stop_list::list(&site.db).await.unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].net, "203.0.113.66");
    assert!(rules[0].active_to.is_some() && rules[0].note.contains("SQL"));
    assert_eq!(visitor.get("/").await.status, StatusCode::FORBIDDEN);
    let mut other = site.client();
    other.peer = Some("198.51.100.7:1000".parse().unwrap());
    assert_eq!(other.get("/").await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn query_cookie_and_masks() {
    let site = site_with_form().await;
    let mut visitor = site.client();
    visitor.peer = Some(ATTACKER.parse().unwrap());
    visitor.cookie = Some("theme=%27%20or%20%271%27%3D%271".into());
    let page = visitor
        .get("/contact/?q=%3Csvg%2Fonload%3Dalert(1)%3E")
        .await;
    assert_eq!(page.status, StatusCode::OK);
    let log = journal(&site).await;
    assert!(
        log.iter()
            .any(|(a, d)| a == "filter.xss" && d.contains("GET[q]")),
        "{log:?}"
    );
    assert!(
        log.iter()
            .any(|(a, d)| a == "filter.sql" && d.contains("COOKIE[theme]")),
        "{log:?}"
    );

    // A page from the exceptions is not checked.
    set(&site, |s| s.masks = vec!["/cont*".into()]).await;
    send_feedback(&mut visitor, "<script>x</script>").await;
    assert_eq!(last_message(&site).await, "<script>x</script>");
    // A disabled filter does not touch the data.
    set(&site, |s| {
        s.masks.clear();
        s.active = false;
    })
    .await;
    send_feedback(&mut visitor, "<iframe src=//evil.example>").await;
    assert_eq!(last_message(&site).await, "<iframe src=//evil.example>");
}

#[tokio::test(flavor = "multi_thread")]
async fn bypass_needs_right_and_session_token() {
    let site = site_with_form().await;
    let editors = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Content".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(
        &site.db,
        editors,
        &[("security".into(), "F".into()), ("form".into(), "R".into())],
    )
    .await
    .unwrap();
    site.user("editor", &[editors]).await;
    site.user("plain", &[]).await;
    let html = "<iframe src=\"https://video.example/embed/1\"></iframe>";

    // With permission F and the session token: data as is.
    let mut editor = site.login("editor").await;
    editor.get("/bitrix/admin/form_list.php?lang=ru").await;
    let token = editor.sessid.clone();
    assert!(!token.is_empty());
    let body = format!(
        "sessid={token}&{}",
        form(&[
            ("WEB_FORM_ID", "feedback"),
            ("NAME", "John"),
            ("EMAIL", "ivan@example.com"),
            ("MESSAGE", html),
        ])
    );
    editor.post("/contact/", &body).await;
    assert_eq!(last_message(&site).await, html);

    // Without the token (a link or form from a foreign site) the filter works.
    send_feedback(&mut editor, html).await;
    assert_eq!(
        last_message(&site).await,
        "<ifr ame src=\"https://video.example/embed/1\"></ifr ame>"
    );
    // A foreign token does not help.
    let mut plain = site.login_any("plain").await;
    let forged = format!(
        "sessid={token}&{}",
        form(&[
            ("WEB_FORM_ID", "feedback"),
            ("NAME", "John"),
            ("EMAIL", "ivan@example.com"),
            ("MESSAGE", html),
        ])
    );
    plain.post("/contact/", &forged).await;
    assert_ne!(last_message(&site).await, html);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_page_needs_rights_and_token() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Proactive filter"), "{}", desk.body);
    let panel = admin.get("/bitrix/admin/security_panel.php?lang=ru").await;
    assert!(
        panel.body.contains("on, reaction: filter"),
        "{}",
        panel.body
    );

    let opened = admin.get(PAGE).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    for text in ["Active response", "Exceptions", "Make the data safe"] {
        assert!(opened.body.contains(text), "{text}");
    }
    // Without the form token settings do not change.
    let change = form(&[
        ("filter_active", "Y"),
        ("filter_action", "clear"),
        ("filter_duration", "60"),
        ("filter_masks", "/bitrix/*\n*/news/*"),
        ("apply", "Y"),
    ]);
    let forged = admin.post(PAGE, &change).await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert_eq!(
        security_filter::get(&site.db).await.unwrap().action,
        "filter"
    );

    let saved = admin.submit(PAGE, &change).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let s = security_filter::get(&site.db).await.unwrap();
    assert_eq!((s.action.as_str(), s.duration, s.log), ("clear", 60, false));
    assert_eq!(s.masks, ["/bitrix/*", "*/news/*"]);

    let bad = admin
        .submit(
            PAGE,
            &form(&[("filter_action", "drop"), ("filter_duration", "5")]),
        )
        .await;
    assert!(
        bad.body.contains("expected filter, clear or none"),
        "{}",
        bad.body
    );

    // Permission T: view only.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Audit".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("security".into(), "T".into())])
        .await
        .unwrap();
    site.user("auditor", &[viewers]).await;
    let mut auditor = site.login("auditor").await;
    let seen = auditor.get(PAGE).await;
    assert!(
        seen.body.contains("Insufficient permissions"),
        "{}",
        seen.body
    );
    let denied = auditor.submit(PAGE, &change).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}
