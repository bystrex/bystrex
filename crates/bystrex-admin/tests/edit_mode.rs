#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Edit mode on the site: the administrator panel, block frames
//! and the parameters dialog that rewrites the block call in the file.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups::{self, GroupInput};
use common::{Client, TestSite};

/// Opens a site page in edit mode, keeping the session cookie.
async fn edit_page(client: &mut Client, path: &str) -> common::Reply {
    let session = client.cookie.clone();
    let reply = client.get(&format!("{path}?bitrix_include_areas=Y")).await;
    client.cookie = session;
    reply
}

/// The block parameters dialog address from an edit mode frame.
fn dialog_link(body: &str, block: &str) -> String {
    let marker = format!("block={}", common::enc(block));
    let at = body
        .find(&marker)
        .unwrap_or_else(|| panic!("no {block} frame: {body}"));
    let start = body[..at].rfind("href=\"").unwrap() + 6;
    let end = start + body[start..].find('"').unwrap();
    body[start..end].replace("&amp;", "&")
}

#[tokio::test(flavor = "multi_thread")]
async fn block_dialog_rewrites_page_file() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;

    // A guest sees neither the panel nor frames, even with the edit mode parameter.
    let mut guest = site.client();
    let home = guest.get("/?bitrix_include_areas=Y").await;
    assert_eq!(home.status, StatusCode::OK);
    assert!(!home.body.contains("bx-panel"));
    assert!(!home.body.contains("bx-edit-area"));

    let mut admin = site.login("admin").await;
    let plain = admin.get("/").await;
    assert!(plain.body.contains("Edit mode: off"), "{}", plain.body);
    assert!(!plain.body.contains("bx-edit-area\""));

    let home = edit_page(&mut admin, "/").await;
    assert_eq!(home.status, StatusCode::OK, "{}", home.body);
    assert!(home.body.contains("Edit mode: on"));
    assert!(home
        .set_cookie
        .as_deref()
        .is_some_and(|c| c.starts_with("BYSTREX_EDIT=Y")));
    let list = dialog_link(&home.body, "bx:iblock.list");
    assert!(list.contains("file=pages%2Findex%2Ehtml"), "{list}");
    let menu = dialog_link(&home.body, "bx:menu");
    assert!(
        menu.contains("local%2Ftemplates%2Fmain%2Flayout%2Ehtml"),
        "{menu}"
    );

    // The dialog: parameter groups and current values from the file.
    let dialog = admin.get(&list).await;
    assert_eq!(dialog.status, StatusCode::OK, "{}", dialog.body);
    assert!(dialog.body.contains("Data source"));
    assert!(dialog.body.contains("Number of elements"));

    let wrong = admin.submit(&list, "iblock=news&limit=0&save=Y").await;
    assert!(
        wrong.body.contains("a number from 1 to 500"),
        "{}",
        wrong.body
    );

    let saved = admin.submit(&list, "iblock=news&limit=5&save=Y").await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(saved.location.as_deref(), Some("/"));
    let page = std::fs::read_to_string(site.root().join("pages/index.html")).unwrap();
    assert!(
        page.contains("{{ block(\"bx:iblock.list\", iblock=\"news\", limit=5) }}"),
        "{page}"
    );
    // An old link points to a call no longer in the file.
    let stale = admin.get(&list).await;
    assert!(
        stale.body.contains("the file has changed"),
        "{}",
        stale.body
    );
    let home = edit_page(&mut admin, "/").await;
    let fresh = dialog_link(&home.body, "bx:iblock.list");
    assert!(fresh.contains("%3A5%7D"), "{fresh}");

    // A menu in the site template: the value comes only from menu/.
    admin.get(&menu).await;
    let missing = admin.submit(&menu, "name=nope&save=Y").await;
    assert!(
        missing.body.contains("there is no value &quot;nope&quot;"),
        "{}",
        missing.body
    );

    // "Read" permission on the main module: the dialog opens, saving is not allowed.
    let readers = groups::save(
        &site.db,
        None,
        &GroupInput {
            name: "Content".into(),
            active: true,
            sort: 100,
            ..GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, readers, &[("main".into(), "R".into())])
        .await
        .unwrap();
    site.user("editor", &[readers]).await;
    let mut editor = site.login("editor").await;
    let home = edit_page(&mut editor, "/").await;
    let list = dialog_link(&home.body, "bx:iblock.list");
    let view = editor.get(&list).await;
    assert!(view
        .body
        .contains("Insufficient permissions for the script."));
    let denied = editor.submit(&list, "iblock=news&limit=9&save=Y").await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}

/// The address from the attribute that precedes the `label` text.
fn link_before(body: &str, label: &str, attr: &str) -> String {
    let at = body
        .find(label)
        .unwrap_or_else(|| panic!("no \"{label}\": {body}"));
    let start = body[..at].rfind(attr).unwrap() + attr.len();
    let end = start + body[start..].find('"').unwrap();
    body[start..end].replace("&amp;", "&")
}

#[tokio::test(flavor = "multi_thread")]
async fn element_buttons_edit_and_delete() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;

    let mut guest = site.client();
    let news = guest.get("/news/?bitrix_include_areas=Y").await;
    assert_eq!(news.status, StatusCode::OK);
    assert!(!news.body.contains("bx-edit-item"));

    let mut admin = site.login("admin").await;
    let news = edit_page(&mut admin, "/news/").await;
    assert!(news.body.contains("data-sessid=\""), "{}", news.body);
    let add = link_before(&news.body, ">Add element<", "href=\"");
    assert!(
        add.contains("IBLOCK_ID=3") && add.ends_with("back=%2Fnews%2F"),
        "{add}"
    );
    let edit = link_before(&news.body, ">Edit<", "href=\"");
    assert!(edit.contains("IBLOCK_ID=3&ID="), "{edit}");
    let id: i64 = edit
        .split("&ID=")
        .nth(1)
        .and_then(|s| s.split('&').next())
        .and_then(|s| s.parse().ok())
        .unwrap();
    // Deletion is the same form, with confirmation; buttons are also in the list block on the home page.
    assert!(news.body.contains("class=\"bx-edit-delete\""));
    let home = edit_page(&mut admin, "/").await;
    assert!(home.body.contains(">Edit<") && home.body.contains(">Add element<"));

    // Saving returns to the site page.
    let form = admin.get(&edit).await;
    assert_eq!(form.status, StatusCode::OK, "{}", form.body);
    let saved = admin
        .submit(&edit, "ACTIVE=Y&NAME=Editing&SORT=500&save=Y")
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(saved.location.as_deref(), Some("/news/"));
    let row = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.name, "Editing");

    // Without the session key deletion fails; with it the element is deleted and we return to the page.
    let forged = admin.post(&edit, "action=delete").await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER);
    assert!(bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .is_some());
    let deleted = admin.submit(&edit, "action=delete").await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER, "{}", deleted.body);
    assert_eq!(deleted.location.as_deref(), Some("/news/"));
    assert!(bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .is_none());

    // A guest after the administrator gets no buttons.
    let again = guest.get("/news/").await;
    assert!(!again.body.contains("bx-edit-item") && !again.body.contains("data-sessid"));

    // A foreign return address is not accepted.
    let outside = format!(
        "{}&back=%2F%2Fevil.example%2F",
        add.split("&back=").next().unwrap()
    );
    let form = admin.get(&outside).await;
    assert!(!form.body.contains("evil.example"), "{}", form.body);
}
