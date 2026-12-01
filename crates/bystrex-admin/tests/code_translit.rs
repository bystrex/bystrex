#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Symbolic code transliteration: the infoblock "Symbolic code"
//! field settings are saved from the form with normalized values,
//! an empty code of a new element comes from the name using them, and the
//! "generate symbolic code" action works by them too.

mod common;

use axum::http::StatusCode;
use bystrex_core::translit::CodeSettings;
use bystrex_core::Project;
use bystrex_db::{elements, groups, iblocks};
use common::{enc, TestSite};

const PRODUCTS: &str = r##"
[iblock]
code = "products"
name = "Products"
type_id = "catalog"
url_list = "#SITE_DIR#/catalog/"
url_element = "#SITE_DIR#/catalog/#ELEMENT_CODE#/"
"##;

fn form(pairs: &[(&str, &str)]) -> String {
    let mut all = vec![
        ("IBLOCK_TYPE_ID", "catalog"),
        ("NAME", "Товары"),
        ("LIST_PAGE_URL", "#SITE_DIR#/catalog/"),
        ("DETAIL_PAGE_URL", "#SITE_DIR#/catalog/#ELEMENT_CODE#/"),
        ("P_COUNT", "0"),
        ("save", "Y"),
    ];
    all.extend_from_slice(pairs);
    all.iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn settings(site: &TestSite) -> Option<CodeSettings> {
    let project = Project::load(site.root()).unwrap();
    project
        .iblock("products")
        .unwrap()
        .header
        .code_translit
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn code_follows_iblock_translit_settings() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    std::fs::write(site.root().join("schema/products.toml"), PRODUCTS).unwrap();
    site.state.reload().await.unwrap();
    let id = iblocks::by_code(&site.db, "products")
        .await
        .unwrap()
        .unwrap()
        .id;
    let edit = format!("/bitrix/admin/iblock_edit.php?type=catalog&lang=ru&admin=Y&ID={id}");
    let page = admin.get(&edit).await;
    assert!(page.body.contains("TRANS_SPACE"), "{}", page.body);

    // Foreign values are normalized: length at most 255, an unknown case becomes
    // lower, replacements only with URL-safe characters.
    let hostile = form(&[
        ("CODE_TRANSLIT", "Y"),
        ("TRANS_LEN", "99999"),
        ("TRANS_CASE", "x"),
        ("TRANS_SPACE", "/"),
        ("TRANS_OTHER", "<script>"),
    ]);
    let saved = admin.submit(&edit, &hostile).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let s = settings(&site).unwrap();
    assert_eq!(
        (
            s.max_len,
            s.case.as_str(),
            s.space.as_str(),
            s.other.as_str()
        ),
        (255, "L", "", "")
    );
    assert!(!s.dedupe);

    // Without the checkbox the settings are cleared.
    admin.get(&edit).await;
    let saved = admin.submit(&edit, &form(&[])).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(settings(&site), None);

    let good = form(&[
        ("CODE_TRANSLIT", "Y"),
        ("TRANS_LEN", "20"),
        ("TRANS_CASE", "U"),
        ("TRANS_SPACE", "_"),
        ("TRANS_OTHER", "_"),
        ("TRANS_EAT", "Y"),
        ("SECTION_CODE_TRANSLIT", "Y"),
        ("SECTION_TRANS_CASE", ""),
        ("SECTION_TRANS_SPACE", "."),
    ]);
    admin.get(&edit).await;
    let saved = admin.submit(&edit, &good).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    site.state.reload().await.unwrap();
    let project = Project::load(site.root()).unwrap();
    let section = project
        .iblock("products")
        .unwrap()
        .header
        .section_code_translit
        .clone();
    let section = section.unwrap();
    assert_eq!((section.case.as_str(), section.space.as_str()), ("", "."));
    assert_eq!(settings(&site).unwrap().case, "U");

    // A new element with an empty code: the code comes from the name by the settings.
    let add = format!("/bitrix/admin/iblock_element_edit.php?IBLOCK_ID={id}&type=catalog&lang=ru");
    let page = admin.get(&add).await;
    assert!(
        page.body.contains("empty means from the name"),
        "{}",
        page.body
    );
    let body = format!(
        "ACTIVE=Y&NAME={}&CODE=&save=Y",
        enc("Кроссовки \"Север\" <b>")
    );
    let saved = admin.submit(&add, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let made = elements::list(&site.db, id, None, 10, 0).await.unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].code, "KROSSOVKI_SEVER_B");

    // A code entered by hand is not replaced.
    admin.get(&add).await;
    let body = format!("ACTIVE=Y&NAME={}&CODE=moy-kod&save=Y", enc("Кеды"));
    admin.submit(&add, &body).await;
    let made = elements::list(&site.db, id, None, 10, 0).await.unwrap();
    assert!(made.iter().any(|e| e.code == "moy-kod"), "{made:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn code_action_uses_iblock_settings() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let path = site.root().join("schema/news.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen(
        "kind = \"content\"",
        "kind = \"content\"\ncode_translit = { case = \"\", space = \"_\", other = \"_\" }",
        1,
    );
    std::fs::write(&path, text).unwrap();
    site.state.reload().await.unwrap();

    let list = "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3&type=news&lang=ru";
    admin.get(list).await;
    let reply = admin.submit(list, "row_action=code:97").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let el = elements::by_id(&site.db, 97).await.unwrap().unwrap();
    assert_eq!(el.code, "New_standard_adopted");
}

#[tokio::test(flavor = "multi_thread")]
async fn section_code_follows_its_own_settings() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let path = site.root().join("schema/news.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen(
        "kind = \"content\"",
        "kind = \"content\"\nsection_code_translit = { case = \"U\", space = \"_\", max_len = 12 }",
        1,
    );
    std::fs::write(&path, text).unwrap();
    site.state.reload().await.unwrap();

    let add = "/bitrix/admin/iblock_section_edit.php?IBLOCK_ID=3&type=news&lang=ru";
    let page = admin.get(add).await;
    assert!(
        page.body.contains("empty means from the name"),
        "{}",
        page.body
    );
    let body = format!(
        "ACTIVE=Y&NAME={}&CODE=+&IBLOCK_SECTION_ID=0&SORT=500&save=Y",
        enc("Пресс-релизы <i>2026</i>")
    );
    let saved = admin.submit(add, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    admin.get(add).await;
    let body = format!("ACTIVE=Y&NAME={}&CODE=svoy&save=Y", enc("Своё"));
    let saved = admin.submit(add, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);

    let tree = bystrex_db::sections::tree(&site.db, 3).await.unwrap();
    let code = |name: &str| {
        tree.iter()
            .find(|(s, _)| s.name.starts_with(name))
            .map(|(s, _)| s.code.clone())
    };
    assert_eq!(code("Пресс").as_deref(), Some("PRESS-RELIZY"));
    assert_eq!(code("Своё").as_deref(), Some("svoy"));
    // Element codes are not transliterated by this: they have their own settings.
    let edit = "/bitrix/admin/iblock_element_edit.php?IBLOCK_ID=3&type=news&lang=ru";
    let page = admin.get(edit).await;
    assert!(
        !page.body.contains("empty means from the name"),
        "{}",
        page.body
    );
}
