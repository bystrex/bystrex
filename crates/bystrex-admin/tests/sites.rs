#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Product settings → Sites": a second site is created in the admin,
//! written to `bystrex.toml` and works right away; an infoblock is bound to the site.

mod common;

use axum::http::StatusCode;
use bystrex_core::config::Config;
use bystrex_db::groups;
use common::{enc, TestSite};

const EDIT: &str = "/bitrix/admin/site_edit.php?lang=ru";
const LIST: &str = "/bitrix/admin/site_admin.php?lang=ru";

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn english(dir: &str) -> Vec<(&'static str, String)> {
    vec![
        ("LID", "en".into()),
        ("ACTIVE", "Y".into()),
        ("NAME", "English".into()),
        ("DOMAINS", "".into()),
        ("DIR", dir.into()),
        ("SORT", "200".into()),
        ("SERVER_URL", "https://example.com".into()),
        ("EMAIL", "en@example.com".into()),
        ("LANGUAGE_ID", "en".into()),
        ("FORMAT_DATE", "MM/DD/YYYY".into()),
        ("FORMAT_DATETIME", "MM/DD/YYYY H:MI:SS T".into()),
        ("WEEK_START", "0".into()),
        ("DIRECTION", "ltr".into()),
        ("TEMPLATE", "main".into()),
        ("R_COUNT", "2".into()),
        ("R0_TEMPLATE", "main".into()),
        ("R0_SORT", "10".into()),
        ("R0_TYPE", "param".into()),
        ("R0_VALUE", "print=Y".into()),
        ("R1_TEMPLATE", "".into()),
        ("save", "Y".into()),
    ]
}

fn body(pairs: &[(&'static str, String)]) -> String {
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    form(&refs)
}

#[tokio::test(flavor = "multi_thread")]
async fn second_site_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    for item in [
        "Product settings",
        "Sites",
        "Site list",
        "Site templates",
        "Language settings",
        "Interface languages",
        "Regional settings",
    ] {
        assert!(desk.body.contains(item), "{item}");
    }
    let list = admin.get(LIST).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("Add site"), "{}", list.body);

    // An error in the folder: the file does not change.
    let before = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    admin.get(EDIT).await;
    let bad = admin.submit(EDIT, &body(&english("/en/x y/"))).await;
    assert_eq!(bad.status, StatusCode::OK, "{}", bad.body);
    let after = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    assert_eq!(before, after);

    // A new site: [[site]] in bystrex.toml, other sections and comments in place.
    let saved = admin.submit(EDIT, &body(&english("/en/"))).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let text = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    assert!(
        text.lines().filter(|l| l.trim() == "[[site]]").count() == 2
            && text.contains("# Proactive protection"),
        "{text}"
    );
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.sites.len(), 2);
    let en = config.site_by_id("en").unwrap();
    assert_eq!(en.site_dir, "/en");
    assert_eq!(en.date_format(), "MM/DD/YYYY");
    assert_eq!(en.week_start(), 0);
    assert_eq!(en.template_rule.len(), 1);
    assert_eq!(config.site().id, "s1");
    let twice = admin.submit(EDIT, &body(&english("/en/"))).await;
    assert!(twice.body.contains("already exists"), "{}", twice.body);

    // The site works right away: a page from pages/en/ sees the site's language and date format.
    std::fs::create_dir_all(site.root().join("pages/en")).unwrap();
    std::fs::write(
        site.root().join("pages/en/index.html"),
        "---\ntitle: Home\n---\n<p id=\"s\">{{ site.id }}|{{ site.lang }}|{{ site.date_format }}</p>",
    )
    .unwrap();
    site.state.reload().await.unwrap();
    let home = admin.get("/en/").await;
    assert!(home.body.contains("en|en|MM/DD/YYYY"), "{}", home.body);

    // The infoblock is bound to the site in its settings: #SITE_DIR# is /en.
    let iblock = "/bitrix/admin/iblock_edit.php?type=news&lang=ru&admin=Y&ID=3";
    let opened = admin.get(iblock).await;
    assert!(opened.body.contains("Site links"), "{}", opened.body);
    let schema = site.root().join("schema/news.toml");
    let original = std::fs::read_to_string(&schema).unwrap();
    let bound = original.replacen(
        "kind = \"content\"",
        "kind = \"content\"\nsites = [\"en\"]",
        1,
    );
    std::fs::write(&schema, &bound).unwrap();
    site.state.reload().await.unwrap();
    let element = bystrex_db::elements::by_id(&site.db, 102)
        .await
        .unwrap()
        .unwrap();
    assert!(
        element
            .url
            .as_deref()
            .unwrap_or("")
            .starts_with("/en/news/"),
        "{:?}",
        element.url
    );
    admin.get(LIST).await;
    let busy = admin.submit(LIST, "row_action=delete:en").await;
    assert!(
        busy.body.contains("has linked infoblocks: news"),
        "{}",
        busy.body
    );
    std::fs::write(&schema, &original).unwrap();
    site.state.reload().await.unwrap();
    let element = bystrex_db::elements::by_id(&site.db, 102)
        .await
        .unwrap()
        .unwrap();
    assert!(
        element.url.as_deref().unwrap_or("").starts_with("/news/"),
        "{:?}",
        element.url
    );

    // Summaries of "Language settings" and "Site templates".
    let langs = admin.get("/bitrix/admin/lang_admin.php?lang=ru").await;
    assert!(langs.body.contains("English"), "{}", langs.body);
    let cultures = admin.get("/bitrix/admin/culture_admin.php?lang=ru").await;
    assert!(
        cultures.body.replace("&#x2f;", "/").contains("MM/DD/YYYY"),
        "{}",
        cultures.body
    );
    let templates = admin.get("/bitrix/admin/template_admin.php?lang=ru").await;
    assert!(
        templates
            .body
            .replace("&#x2f;", "/")
            .contains("local/templates/main"),
        "{}",
        templates.body
    );

    // The default site is not deleted; the second one is, the file is back to [site].
    admin.get(LIST).await;
    let refused = admin.submit(LIST, "row_action=delete:s1").await;
    assert!(
        refused.body.contains("cannot be deleted"),
        "{}",
        refused.body
    );
    let removed = admin.submit(LIST, "row_action=delete:en").await;
    assert_eq!(removed.status, StatusCode::SEE_OTHER, "{}", removed.body);
    let text = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    assert!(
        text.contains("\n[site]\n") && !text.lines().any(|l| l.trim() == "[[site]]"),
        "{text}"
    );

    // Without main module permission there is no section.
    site.user("editor", &[]).await;
    let mut editor = site.login_any("editor").await;
    let denied = editor.get(LIST).await;
    assert_ne!(denied.status, StatusCode::OK);
}
