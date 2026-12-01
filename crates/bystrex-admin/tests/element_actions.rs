#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Copy" and "add section link" in the element list:
//! a copy is a new record with the original's fields, a link
//! adds a section without changing the main one. Foreign elements and sections are untouched.

mod common;

use axum::http::StatusCode;
use bystrex_db::{elements, groups};
use common::{enc, TestSite};

const LIST: &str = "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3&type=news&lang=ru";
const EDIT: &str = "/bitrix/admin/iblock_element_edit.php?IBLOCK_ID=3&type=news&lang=ru";

async fn editor() -> (TestSite, common::Client) {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let client = site.login("editor").await;
    (site, client)
}

#[tokio::test]
async fn copy_creates_a_new_element() {
    let (site, mut client) = editor().await;
    let list = client.get(LIST).await;
    assert!(list.body.contains("ID=85&amp;action=copy"), "{}", list.body);
    let form = client.get(&format!("{EDIT}&ID=85")).await;
    assert!(form.body.contains("action=copy"), "{}", form.body);

    // `count` counts active elements.
    let active = elements::count(&site.db, 3, None).await.unwrap();
    let copy_url = format!("{EDIT}&ID=85&action=copy");
    let form = client.get(&copy_url).await;
    assert_eq!(form.status, StatusCode::OK);
    assert!(form.body.contains("adding an element"), "{}", form.body);
    assert!(
        form.body.contains("value=\"Year in review\""),
        "{}",
        form.body
    );
    assert!(!form.body.contains("value=\"e-2\""), "{}", form.body);

    let body = format!(
        "ACTIVE=Y&NAME={}&CODE=year-in-review-copy&XML_ID=&IBLOCK_SECTION%5B%5D=10&save=Y",
        enc("Year in review (copy)")
    );
    let saved = client.submit(&copy_url, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(
        elements::count(&site.db, 3, None).await.unwrap(),
        active + 1
    );
    let source = elements::by_id(&site.db, 85).await.unwrap().unwrap();
    assert_eq!(source.name, "Year in review");
    assert_eq!(source.code, "year-in-review");
    assert_eq!(source.xml_id.as_deref(), Some("e-2"));

    // An element of another infoblock is not copied through this infoblock.
    let reply = client.get(&format!("{EDIT}&ID=204&action=copy")).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    // Without the token no copy is created.
    let reply = client.post(&copy_url, &body).await;
    assert_ne!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        elements::count(&site.db, 3, None).await.unwrap(),
        active + 1
    );
}

#[tokio::test]
async fn section_binding_is_added() {
    let (site, mut client) = editor().await;
    let list = client.get(LIST).await;
    assert!(list.body.contains("add a section link"));
    let before = elements::section_ids(&site.db, 85).await.unwrap();
    let main = elements::by_id(&site.db, 85)
        .await
        .unwrap()
        .unwrap()
        .section_id;
    let reply = client
        .submit(LIST, "action=section_add&ID=85&ID=204&section_to=12")
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let after = elements::section_ids(&site.db, 85).await.unwrap();
    assert!(after.contains(&12), "{after:?}");
    for id in &before {
        assert!(after.contains(id), "{before:?} → {after:?}");
    }
    let el = elements::by_id(&site.db, 85).await.unwrap().unwrap();
    assert_eq!(el.section_id, main.or(Some(12)));
    // The element of another infoblock is untouched.
    assert!(elements::section_ids(&site.db, 204)
        .await
        .unwrap()
        .iter()
        .all(|s| *s != 12));

    // A repeat does not duplicate the link; a nonexistent section is dropped.
    client
        .submit(LIST, "action=section_add&ID=85&section_to=12")
        .await;
    client
        .submit(LIST, "action=section_add&ID=85&section_to=999999")
        .await;
    assert_eq!(elements::section_ids(&site.db, 85).await.unwrap(), after);

    // No section selected: an error on the element.
    let reply = client
        .submit(LIST, "action=section_add&ID=85&section_to=0")
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(
        reply.body.contains("No section selected."),
        "{}",
        reply.body
    );
}

#[tokio::test]
async fn code_is_made_from_name() {
    let (site, mut client) = editor().await;
    let list = client.get(LIST).await;
    assert!(list.body.contains("code:97"), "{}", list.body);
    let reply = client.submit(LIST, "row_action=code:97").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let el = elements::by_id(&site.db, 97).await.unwrap().unwrap();
    assert_eq!(el.code, "new-standard-adopted");

    // Markup in the name does not get into the code; the foreign infoblock is untouched.
    let edit = format!("{EDIT}&ID=110");
    client.get(&edit).await;
    let body = format!(
        "NAME={}&CODE=draft&save=Y",
        enc("<script>alert(1)</script> Draft #5")
    );
    let reply = client.submit(&edit, &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    client.get(LIST).await;
    let reply = client
        .submit(LIST, "action=code&ID=110&ID=204&apply_action=Y")
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let code = elements::by_id(&site.db, 110).await.unwrap().unwrap().code;
    assert!(code.contains("draft-5"), "{code}");
    assert!(
        code.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "{code}"
    );
    let other = elements::by_id(&site.db, 204).await.unwrap().unwrap();
    assert_eq!(other.code, "site-audit");
}
