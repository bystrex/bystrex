#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Site structure": `pages/` pages and `menu/` menus from the admin,
//! without files and the CLI. The admin writes the files, checks them and reloads the site.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use common::{enc, TestSite};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_and_menus_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Files and folders"));

    let root = "/bitrix/admin/fileman_admin.php?lang=ru&path=%2F";
    let list = admin.get(root).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("Menu &quot;top&quot;"), "{}", list.body);
    assert!(list.body.contains("index.html"), "{}", list.body);

    // A new page: a file with front matter, a page on the site.
    let new = "/bitrix/admin/fileman_html_edit.php?lang=ru&new=Y&dir=%2F";
    admin.get(new).await;
    let content = "<p>Phone: 100-200</p>";
    let saved = admin
        .submit(
            new,
            &form(&[
                ("FILENAME", "delivery.html"),
                ("TITLE", "Contacts"),
                ("DESCRIPTION", "How to find us"),
                ("LAYOUT", "page.html"),
                ("CONTENT", content),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let text = std::fs::read_to_string(site.root().join("pages/delivery.html")).unwrap();
    assert_eq!(
        text,
        format!("---\ntitle: Contacts\ndescription: How to find us\n---\n{content}")
    );
    let mut guest = site.client();
    let shown = guest.get("/delivery/").await;
    assert_eq!(shown.status, StatusCode::OK);
    assert!(shown.body.contains("Phone: 100-200"));

    // The same address a second time and a markup error: the file does not change.
    let twice = admin
        .submit(new, &form(&[("FILENAME", "delivery.md"), ("save", "Y")]))
        .await;
    assert!(twice
        .body
        .contains("already exists: pages&#x2f;delivery.html"));
    let edit = "/bitrix/admin/fileman_html_edit.php?lang=ru&path=pages%2Fdelivery.html";
    let broken = admin
        .submit(edit, &form(&[("CONTENT", "{% if %}"), ("save", "Y")]))
        .await;
    assert!(
        broken.body.contains("Content markup error"),
        "{}",
        broken.body
    );
    assert_eq!(
        std::fs::read_to_string(site.root().join("pages/delivery.html")).unwrap(),
        text
    );

    // Menu: level 2 is a subitem; the site shows the new item.
    let menu = "/bitrix/admin/fileman_menu_edit.php?lang=ru&name=top";
    let opened = admin.get(menu).await;
    assert!(opened.body.contains("News"), "{}", opened.body);
    let saved = admin
        .submit(
            menu,
            &form(&[
                ("M_COUNT", "3"),
                ("M0_LEVEL", "1"),
                ("M0_TITLE", "Home"),
                ("M0_URL", "/"),
                ("M1_LEVEL", "1"),
                ("M1_TITLE", "About us"),
                ("M1_URL", "/about/"),
                ("M2_LEVEL", "2"),
                ("M2_TITLE", "Contacts"),
                ("M2_URL", "/delivery/"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let toml = std::fs::read_to_string(site.root().join("menu/top.toml")).unwrap();
    let parsed = bystrex_core::menu::Menu::parse(&toml).unwrap();
    assert_eq!(parsed.items.len(), 2);
    assert_eq!(parsed.items[1].children[0].url, "/delivery/");
    let home = guest.get("/").await.body;
    assert!(
        home.contains("About us") && !home.contains(">News<"),
        "{home}"
    );

    // A new menu; a menu from the site template cannot be deleted, an unused one can.
    let new_menu = "/bitrix/admin/fileman_menu_edit.php?lang=ru&new=Y";
    admin.get(new_menu).await;
    let created = admin
        .submit(
            new_menu,
            &form(&[
                ("NAME", "footer"),
                ("M_COUNT", "1"),
                ("M0_LEVEL", "1"),
                ("M0_TITLE", "Contacts"),
                ("M0_URL", "/delivery/"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(created.status, StatusCode::SEE_OTHER, "{}", created.body);
    assert!(site.root().join("menu/footer.toml").is_file());
    admin.get(root).await;
    let used = admin.submit(root, "row_action=delete_menu:top").await;
    assert!(
        used.body
            .contains("is output in files: local&#x2f;templates&#x2f;main&#x2f;layout.html"),
        "{}",
        used.body
    );
    let gone = admin.submit(root, "row_action=delete_menu:footer").await;
    assert_eq!(gone.status, StatusCode::SEE_OTHER, "{}", gone.body);
    assert!(!site.root().join("menu/footer.toml").exists());

    // Deleting a page.
    let deleted = admin
        .submit(root, "row_action=delete:pages/delivery.html")
        .await;
    assert_eq!(deleted.status, StatusCode::SEE_OTHER, "{}", deleted.body);
    assert!(!site.root().join("pages/delivery.html").exists());
    assert_eq!(guest.get("/delivery/").await.status, StatusCode::NOT_FOUND);

    // "View" permission on the structure: the list is visible, changes are not allowed.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Structure: view".into(),
            active: true,
            sort: 100,
            ..groups::GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("fileman".into(), "R".into())])
        .await
        .unwrap();
    site.user("viewer", &[viewers]).await;
    let mut viewer = site.login("viewer").await;
    let seen = viewer.get(root).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(!seen.body.contains("New page"));
    let denied = viewer
        .submit(menu, &form(&[("M_COUNT", "0"), ("save", "Y")]))
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
}
