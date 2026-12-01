#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Folder menus in the admin ("Files and folders"): `path=/folder/`
//! edits `[[folder]]` of the same menu file, like `.<type>.menu.php` in a Bitrix
//! folder. Saving one folder does not touch the menus of other folders and does not lose
//! item fields not in the table: additional links, parameters,
//! condition. A foreign path and a request without the token are rejected.

mod common;

use axum::http::StatusCode;
use bystrex_core::menu::Menu;
use bystrex_db::groups;
use common::{enc, TestSite};

const TOP: &str = r#"
[[item]]
title = "Home"
url = "/"

[[item]]
title = "About the company"
url = "/about/"
additional = ["/company/"]
params = { icon = "info" }
condition = "$USER->IsAuthorized()"

[[folder]]
path = "/about/"

[[folder.item]]
title = "History"
url = "/about/history/"
"#;

const EDIT: &str = "/bitrix/admin/fileman_menu_edit.php?lang=ru&name=top";

fn form(rows: &[(&str, &str, &str)]) -> String {
    let mut out = format!("M_COUNT={}&save=Y", rows.len());
    for (n, (level, title, url)) in rows.iter().enumerate() {
        out.push_str(&format!(
            "&M{n}_LEVEL={level}&M{n}_TITLE={}&M{n}_URL={}",
            enc(title),
            enc(url)
        ));
    }
    out
}

fn menu(site: &TestSite) -> Menu {
    Menu::parse(&std::fs::read_to_string(site.root().join("menu/top.toml")).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn folder_menu_is_edited_in_place() {
    let site = TestSite::new().await;
    site.filter_off().await;
    std::fs::write(site.root().join("menu/top.toml"), TOP).unwrap();
    std::fs::create_dir_all(site.root().join("pages/about")).unwrap();
    std::fs::write(
        site.root().join("pages/about/history.md"),
        "---\ntitle: History\n---\nText\n",
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;

    // The folder is visible in the site structure and in the root menu form.
    let list = admin
        .get("/bitrix/admin/fileman_admin.php?lang=ru&path=%2Fabout")
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(
        list.body.contains("Menu &quot;top&quot; of the folder"),
        "{}",
        list.body
    );
    let root = admin.get(EDIT).await;
    assert!(
        root.body.contains("Menu of folder &#x2f;about&#x2f;"),
        "{}",
        root.body
    );

    let about = format!("{EDIT}&path={}", enc("/about/"));
    let page = admin.get(&about).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert!(page.body.contains("value=\"History\""), "{}", page.body);
    let saved = admin
        .submit(
            &about,
            &form(&[
                ("1", "History", "/about/history/"),
                ("1", "Team", "/about/team/"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let m = menu(&site);
    let titles: Vec<_> = m.folders[0]
        .items
        .iter()
        .map(|i| i.title.as_str())
        .collect();
    assert_eq!(titles, ["History", "Team"]);
    assert_eq!(m.items.len(), 2, "the root menu is untouched");

    // The root menu: fields of "About" not in the table are kept.
    admin.get(EDIT).await;
    let saved = admin
        .submit(
            EDIT,
            &form(&[
                ("1", "About the company", "/about/"),
                ("1", "News", "/news/"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let m = menu(&site);
    assert_eq!(m.items[0].additional, ["/company/"]);
    assert_eq!(m.items[0].params["icon"], "info");
    assert!(m.items[0].condition.is_some());
    assert!(m.items[1].condition.is_none());
    assert_eq!(m.folders[0].items.len(), 2, "the folder menu is untouched");

    // A new folder is added to the same file.
    let news = format!("{EDIT}&path={}", enc("/news/"));
    admin.get(&news).await;
    let saved = admin
        .submit(&news, &form(&[("1", "Archive", "/news/archive/")]))
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(
        menu(&site).in_dir("/news/", "/").unwrap().items[0].title,
        "Archive"
    );

    // Attack: a path with `..`, without a trailing `/`, or for a new menu is not found; without
    // the token the file does not change.
    for bad in ["/../etc/", "/a//b/", "/about", "%2Fabout%2F&new=Y"] {
        let url = format!("{EDIT}&path={}", bad.replace('/', "%2F"));
        let url = if bad.contains('%') {
            format!("/bitrix/admin/fileman_menu_edit.php?lang=ru&path={bad}")
        } else {
            url
        };
        assert_eq!(admin.get(&url).await.status, StatusCode::NOT_FOUND, "{bad}");
    }
    let before = menu(&site);
    let reply = admin
        .post(&about, &form(&[("1", "Foreign", "/evil/")]))
        .await;
    assert_ne!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(menu(&site), before);
}
