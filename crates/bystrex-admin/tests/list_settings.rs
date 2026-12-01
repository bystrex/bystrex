#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The element list "Configure" dialog: columns, their order,
//! sorting and page size are stored per "user + screen" pair;
//! "Reset" returns the default view. Foreign and corrupted values
//! are not saved, the form is not accepted without the token.

mod common;

use axum::http::StatusCode;
use bystrex_db::{groups, user_options};
use common::{enc, Client, TestSite};

const LIST: &str = "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3&type=news&lang=ru";

/// Table column labels in order: a column header is a sort link.
fn headers(body: &str) -> Vec<String> {
    let head = body
        .split("<thead>")
        .find(|part| part.contains("bx-col-menu"))
        .and_then(|part| part.split("</thead>").next())
        .unwrap_or_default();
    head.split("<th>")
        .skip(1)
        .filter_map(|th| th.split('>').nth(1)?.split(['<', ' ']).next())
        .map(str::to_owned)
        .collect()
}

async fn two_admins() -> (TestSite, i64, Client, Client) {
    let site = TestSite::new().await;
    let id = site.user("editor", &[groups::ADMINS]).await;
    site.user("other", &[groups::ADMINS]).await;
    let editor = site.login("editor").await;
    let other = site.login("other").await;
    (site, id, editor, other)
}

#[tokio::test]
async fn columns_sort_and_size_are_personal() {
    let (_site, _, mut editor, mut other) = two_admins().await;
    let reply = editor.get(LIST).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.body.contains("Customize"), "{}", reply.body);
    let defaults = headers(&reply.body);
    assert_eq!(defaults, ["Name", "Active", "Sort", "Modified", "ID"]);

    let form = "list_settings=save&columns=TAGS&pos_TAGS=5&columns=NAME&pos_NAME=10\
                &columns=ID&pos_ID=20&by=ID&order=desc&size=10";
    let reply = editor.submit(LIST, form).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);

    let reply = editor.get(LIST).await;
    assert_eq!(headers(&reply.body), ["Tags", "Name", "ID"]);
    assert!(reply.body.contains(">ID ↓</a>"), "{}", reply.body);
    // Element tags are visible in a column.
    assert!(reply.body.contains("company"), "{}", reply.body);
    // Address parameters override the saved settings without changing them.
    let reply = editor.get(&format!("{LIST}&by=NAME&order=asc")).await;
    assert!(reply.body.contains(">Name ↑</a>"), "{}", reply.body);
    let reply = editor.get(LIST).await;
    assert!(reply.body.contains(">ID ↓</a>"), "{}", reply.body);

    // Another user sees the default list.
    let reply = other.get(LIST).await;
    assert_eq!(headers(&reply.body), defaults);

    // "Reset" deletes personal settings.
    editor.get(LIST).await;
    let reply = editor.submit(LIST, "list_settings=reset").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let reply = editor.get(LIST).await;
    assert_eq!(headers(&reply.body), defaults);
}

#[tokio::test]
async fn hostile_settings_are_refused_or_ignored() {
    let (site, user, mut editor, _other) = two_admins().await;
    editor.get(LIST).await;
    // Without the token: refused, nothing saved.
    let reply = editor
        .post(LIST, "list_settings=save&columns=TAGS&by=TAGS")
        .await;
    assert_ne!(reply.status, StatusCode::SEE_OTHER);
    let screen = "iblock_element_list:3";
    assert!(user_options::get(&site.db, user, screen)
        .await
        .unwrap()
        .is_none());

    // Foreign fields, markup, huge numbers and duplicates are dropped.
    let evil = enc("\"><script>alert(1)</script>");
    let many = "&columns=NAME".repeat(2000);
    let form = format!(
        "list_settings=save&columns={evil}&columns={}&columns=CODE&pos_CODE=99999999999\
         {many}&by={}&order=sideways&size=100000",
        enc("NAME) DROP TABLE elements"),
        enc("ID; DROP TABLE users")
    );
    let reply = editor.submit(LIST, &form).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let saved = user_options::get(&site.db, user, screen)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        saved,
        serde_json::json!({"columns": ["NAME", "CODE"], "by": "SORT", "order": "asc", "size": 20})
    );
    let reply = editor.get(LIST).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(!reply.body.contains("<script>alert(1)"), "{}", reply.body);
    assert_eq!(headers(&reply.body), ["Name", "Symbolic"]);

    // A corrupted value in the database gives the default view.
    user_options::set(
        &site.db,
        user,
        screen,
        &serde_json::json!({"columns": "NAME", "by": 5, "size": -1}),
    )
    .await
    .unwrap();
    let reply = editor.get(LIST).await;
    assert_eq!(headers(&reply.body).len(), 5, "{}", reply.body);
    // The database does not accept a value that is too large.
    let big = serde_json::json!({"columns": ["x".repeat(user_options::MAX_VALUE)]});
    assert!(user_options::set(&site.db, user, screen, &big)
        .await
        .is_err());
}
