#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Sections in the admin: the form, addresses by the path of codes,
//! protection from nesting into itself, deleting a subtree with elements.

mod common;

use axum::http::StatusCode;
use bystrex_db::{elements, groups, iblocks, sections};
use common::{enc, TestSite};
use serde_json::{json, Map};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test(flavor = "multi_thread")]
async fn section_form_tree_and_delete() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let news = iblocks::by_code(&site.db, "news")
        .await
        .unwrap()
        .unwrap()
        .id;
    let new = format!("/bitrix/admin/iblock_section_edit.php?IBLOCK_ID={news}&type=news&lang=ru");
    let page = admin.get(&new).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);

    let bad = admin.submit(&new, "NAME=&ACTIVE=Y&SORT=500").await;
    assert!(
        bad.body
            .contains("The &quot;Name&quot; field is not filled in."),
        "{}",
        bad.body
    );

    let saved = admin
        .submit(
            &new,
            &form(&[
                ("NAME", "World"),
                ("CODE", "world"),
                ("ACTIVE", "Y"),
                ("SORT", "100"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let all = sections::tree(&site.db, news).await.unwrap();
    let world = all.iter().find(|(s, _)| s.code == "world").unwrap().0.id;
    let child = admin
        .submit(
            &new,
            &form(&[
                ("NAME", "Europe"),
                ("CODE", "europe"),
                ("ACTIVE", "Y"),
                ("IBLOCK_SECTION_ID", &world.to_string()),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(child.status, StatusCode::SEE_OTHER, "{}", child.body);
    let all = sections::tree(&site.db, news).await.unwrap();
    let europe = all
        .iter()
        .find(|(s, _)| s.code == "europe")
        .unwrap()
        .0
        .clone();
    assert_eq!(europe.url.as_deref(), Some("/news/world/europe/"));

    // Changing the parent code changes subsection addresses; nesting into a subsection is not allowed.
    let edit = format!("{new}&ID={world}");
    let cycle = admin
        .submit(
            &edit,
            &form(&[
                ("NAME", "World"),
                ("CODE", "planet"),
                ("ACTIVE", "Y"),
                ("IBLOCK_SECTION_ID", &europe.id.to_string()),
            ]),
        )
        .await;
    assert!(cycle.body.contains("cannot be nested"), "{}", cycle.body);
    admin
        .submit(
            &edit,
            &form(&[
                ("NAME", "World"),
                ("CODE", "planet"),
                ("ACTIVE", "Y"),
                ("IBLOCK_SECTION_ID", "0"),
                ("save", "Y"),
            ]),
        )
        .await;
    let moved = sections::by_id(&site.db, europe.id).await.unwrap().unwrap();
    assert_eq!(moved.url.as_deref(), Some("/news/planet/europe/"));

    // The level list and subsections.
    let list = format!("/bitrix/admin/iblock_section_admin.php?IBLOCK_ID={news}&type=news&lang=ru&find_section_section=0");
    let top = admin.get(&list).await;
    assert_eq!(top.status, StatusCode::OK, "{}", top.body);
    assert!(top.body.contains("World") && !top.body.contains("Europe"));
    let inner = admin
        .get(&format!("/bitrix/admin/iblock_section_admin.php?IBLOCK_ID={news}&type=news&lang=ru&find_section_section={world}"))
        .await;
    assert!(inner.body.contains("Europe"), "{}", inner.body);

    // Deleting a subtree: an element only in the subsection is deleted.
    let mut fields = Map::new();
    fields.insert("IBLOCK_ID".into(), json!(news));
    fields.insert("NAME".into(), json!("Europe news"));
    fields.insert("IBLOCK_SECTION".into(), json!([europe.id]));
    let element = site
        .state
        .save_element(None, fields)
        .await
        .unwrap()
        .unwrap();
    let gone = admin
        .submit(&list, &format!("row_action=delete:{world}"))
        .await;
    assert_eq!(gone.status, StatusCode::SEE_OTHER, "{}", gone.body);
    assert!(sections::by_id(&site.db, europe.id)
        .await
        .unwrap()
        .is_none());
    assert!(elements::by_id(&site.db, element).await.unwrap().is_none());
}
