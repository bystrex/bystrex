#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Migrating menus: `menu` records, the `.<type>.menu.php` files of the previous
//! site's folders, are collected into `menu/<type>.toml` with `[[folder]]` for menus
//! of nested folders. Relative links are relative to the menu folder; an item with a condition
//! is hidden and goes to the checklist. Attack: a script link, a foreign type and escaping
//! the folder are not written; a filled menu is not overwritten by a repeat.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_core::menu::Menu;
use serde_json::{json, Value};

async fn import(dir: &Path, records: Vec<Value>, want: ExitCode) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["records"].as_array_mut().unwrap().extend(records);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(commands::import(dir, &file, false).await.unwrap(), want);
}

fn menu(dir: &Path, name: &str) -> Menu {
    Menu::parse(&std::fs::read_to_string(dir.join(format!("menu/{name}.toml"))).unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn menus_move_with_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    // In a new project the menu is empty: the previous site's menu takes its place.
    assert!(menu(&dir, "top").items.is_empty());
    import(
        &dir,
        vec![
            json!({"kind": "menu", "type": "top", "dir": "/", "items": [
                {"title": "Home", "url": "/"},
                {"title": "About  the company", "url": "about/", "additional": ["company/"],
                 "params": {"icon": "<b>"}},
                {"title": "Account", "url": "/personal/", "condition": "$USER->IsAuthorized()"},
                {"title": "Script", "url": " JavaScript:alert(1)"},
                {"title": "Mail", "url": "mailto:info@site.test"}
            ]}),
            json!({"kind": "menu", "type": "left", "dir": "/about/", "items": [
                {"title": "History", "url": "history/"},
                {"title": "Jobs", "url": "/jobs/", "additional": ["data:text/html,x"]}
            ]}),
            json!({"kind": "menu", "type": "left", "dir": "/", "items": [
                {"title": "News", "url": "/news/"}
            ]}),
            // `.left.menu_ext.php` with `bitrix:menu.sections`: infoblock sections.
            json!({"kind": "menu", "type": "left", "dir": "/news/", "items": [],
                   "sections": {"iblock": "news", "depth": 99}}),
            json!({"kind": "menu", "type": "bottom", "dir": "/", "items": [],
                   "sections": {"iblock": "../news"}}),
            // Untrusted input: a type with a path, escaping the folder.
            json!({"kind": "menu", "type": "../evil", "dir": "/", "items": []}),
            json!({"kind": "menu", "type": "side", "dir": "/../etc/", "items": []}),
        ],
        ExitCode::FAILURE,
    )
    .await;

    let top = menu(&dir, "top");
    let urls: Vec<_> = top.items.iter().map(|i| i.url.as_str()).collect();
    assert_eq!(
        urls,
        ["/", "/about/", "/personal/", "mailto:info@site.test"]
    );
    assert_eq!(top.items[1].title, "About the company");
    assert_eq!(top.items[1].additional, ["/company/"]);
    assert_eq!(top.items[1].params["icon"], "<b>");
    assert!(top.items[2].condition.is_some());
    let left = menu(&dir, "left");
    assert_eq!(left.items[0].title, "News");
    let about = left.in_dir("/about/", "/").unwrap().items;
    assert_eq!(about[0].url, "/about/history/");
    assert!(about[1].additional.is_empty(), "{:?}", about[1]);
    assert!(!dir.join("evil.toml").exists() && !dir.join("menu/side.toml").exists());
    let news = left.in_dir("/news/", "/").unwrap();
    assert!(news.items.is_empty());
    let sections = news.sections.unwrap();
    assert_eq!((sections.iblock.as_str(), sections.depth), ("news", 10));
    // The foreign infoblock code is dropped; the menu is written without sections.
    assert_eq!(menu(&dir, "bottom").sections, None);

    let checklist = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(checklist.contains("## Menus"), "{checklist}");
    assert!(checklist.contains("`$USER->IsAuthorized()`"), "{checklist}");
    assert!(checklist.contains("`Script`"), "{checklist}");

    // A repeat does not overwrite a menu edited after migration.
    let mut edited = top.clone();
    edited.items.truncate(1);
    std::fs::write(dir.join("menu/top.toml"), edited.to_toml().unwrap()).unwrap();
    import(
        &dir,
        vec![json!({"kind": "menu", "type": "top", "dir": "/", "items": [
            {"title": "Other", "url": "/other/"}
        ]})],
        ExitCode::SUCCESS,
    )
    .await;
    assert_eq!(menu(&dir, "top"), edited);
    let checklist = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(checklist.contains("left as is"), "{checklist}");
}
