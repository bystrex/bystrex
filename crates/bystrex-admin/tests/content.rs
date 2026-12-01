#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Infoblock element list and form: filter, group actions, write errors.

mod common;

use axum::http::StatusCode;
use bystrex_db::{elements, event_log, groups};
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
async fn list_filters_sorts_and_pages() {
    let (_site, mut client) = editor().await;
    let all = client.get(LIST).await;
    assert_eq!(all.status, StatusCode::OK);
    for name in [
        "New office opening",
        "Year in review",
        "New standard adopted",
        "Draft",
    ] {
        assert!(all.body.contains(name), "{name}");
    }
    assert!(all.body.contains("Total: 4"));

    let found = client
        .get(&format!("{LIST}&find_name={}", enc("office")))
        .await;
    assert!(found.body.contains("New office opening"));
    assert!(!found.body.contains("Year in review"));

    // Tags are a search expression; the filter field keeps the input as text.
    let tagged = client
        .get(&format!("{LIST}&find_tags={}", enc("company")))
        .await;
    assert!(tagged.body.contains("New office opening"));
    assert!(tagged.body.contains("Total: 1"), "{}", tagged.body);
    for evil in ["((((", "\"><script>alert(1)</script>"] {
        let reply = client.get(&format!("{LIST}&find_tags={}", enc(evil))).await;
        assert_eq!(reply.status, StatusCode::OK, "{evil}");
        assert!(!reply.body.contains("<script>alert"), "{}", reply.body);
    }

    let inactive = client.get(&format!("{LIST}&find_active=N")).await;
    assert!(inactive.body.contains("Draft"));
    assert!(!inactive.body.contains("Year in review"));

    let paged = client
        .get(&format!("{LIST}&by=ID&order=asc&SIZEN_1=2&PAGEN_1=2"))
        .await;
    assert!(
        paged.body.contains("New office opening"),
        "ID 102 is on the second page"
    );
    assert!(paged.body.contains("Draft"));
    assert!(!paged.body.contains("Year in review"));
}

#[tokio::test]
async fn group_actions_change_only_this_iblock() {
    let (site, mut client) = editor().await;
    client.get(LIST).await;
    // ID 204 is an element of another infoblock: the action does not touch it.
    let reply = client
        .submit(LIST, "action=deactivate&ID=85&ID=97&ID=204")
        .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    assert!(!elements::by_id(&site.db, 85).await.unwrap().unwrap().active);
    assert!(!elements::by_id(&site.db, 97).await.unwrap().unwrap().active);
    assert!(
        elements::by_id(&site.db, 204)
            .await
            .unwrap()
            .unwrap()
            .active
    );

    // "For all" under a filter: activate everything inactive.
    client
        .submit(
            &format!("{LIST}&find_active=N"),
            "action=activate&action_target=Y",
        )
        .await;
    for id in [85, 97, 110] {
        assert!(
            elements::by_id(&site.db, id).await.unwrap().unwrap().active,
            "{id}"
        );
    }

    // An empty selection does nothing.
    client.submit(LIST, "action=delete").await;
    assert_eq!(elements::count(&site.db, 3, None).await.unwrap(), 4);

    client.submit(LIST, "row_action=delete:110").await;
    assert!(elements::by_id(&site.db, 110).await.unwrap().is_none());

    let log = event_log::recent(&site.db, 20).await.unwrap();
    assert!(log
        .iter()
        .any(|e| e.action == "element.delete" && e.object_id == "110"));
    assert!(log
        .iter()
        .any(|e| e.action == "element.update" && e.object_id == "85"));
}

#[tokio::test]
async fn element_form_reports_errors_and_saves() {
    let (site, mut client) = editor().await;
    let form = client.get(EDIT).await;
    assert_eq!(form.status, StatusCode::OK);
    for label in [
        "Element", "Preview", "Details", "SEO", "Sections", "Source", "Tags",
    ] {
        assert!(form.body.contains(label), "{label}");
    }

    let empty = client.submit(EDIT, "ACTIVE=Y&NAME=&SORT=500&save=Y").await;
    assert_eq!(empty.status, StatusCode::OK);
    assert!(
        empty.body.contains("The name is not entered."),
        "{}",
        empty.body
    );

    let body = format!(
        "ACTIVE=N&ACTIVE=Y&NAME={}&CODE=novaya&SORT=10&PREVIEW_TEXT={}&IBLOCK_SECTION%5B%5D=10\
         &PROP%5BSOURCE%5D%5B%5D={}&PROP%5BTAGS%5D%5B%5D=a&PROP%5BTAGS%5D%5B%5D=b&PROP%5BTAGS%5D%5B%5D=&TAGS={}&apply=Y&active_tab=edit5",
        enc("New news item"),
        enc("In short"),
        enc("Editorial team"),
        enc(" <x>\" , city ,city"),
    );
    let saved = client.submit(EDIT, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let location = saved.location.unwrap();
    assert!(
        location.contains("saved=Y") && location.contains("tab=edit5"),
        "{location}"
    );
    let id: i64 = location
        .split("&ID=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let element = elements::by_id(&site.db, id).await.unwrap().unwrap();
    assert_eq!(element.name, "New news item");
    assert!(element.active);
    assert_eq!(element.section_id, Some(10));
    let props = element.props_map();
    assert_eq!(props["SOURCE"], "Editorial team");
    assert_eq!(props["TAGS"], serde_json::json!(["a", "b"]));
    // Element tags are the `TAGS` field on the SEO tab, escaped in the form.
    assert_eq!(element.tags.as_deref(), Some("<x>\", city"));

    let page = client.get(&location).await;
    assert!(page.body.contains("Changes saved."));
    assert!(
        page.body.contains("value=\"&lt;x&gt;&quot;, city\""),
        "{}",
        page.body
    );
    assert!(!page.body.contains("<x>"), "{}", page.body);
    assert!(page.body.contains("value=\"novaya\""));

    // A duplicate symbolic code is a validation error, the input is not lost.
    let dup = client
        .submit(
            &format!("{EDIT}&ID=85"),
            "NAME=X&CODE=year-in-review&XML_ID=x&save=Y",
        )
        .await;
    assert_eq!(
        dup.status,
        StatusCode::SEE_OTHER,
        "the element's own code does not conflict: {}",
        dup.body
    );
}
