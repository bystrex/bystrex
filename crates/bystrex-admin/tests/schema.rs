#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Schema through the interface: a type and an infoblock created
//! in the admin are indistinguishable from those described in a file; data deletion needs confirmation.

mod common;

use axum::http::StatusCode;
use bystrex_core::sites::SiteDirs;
use bystrex_core::Project;
use bystrex_db::groups::{self, GroupInput};
use bystrex_db::{elements, iblocks, Db};
use common::{enc, TestSite};
use serde_json::{json, Map};

const TYPE_EDIT: &str = "/bitrix/admin/iblock_type_edit.php?lang=ru";
const NEW_IBLOCK: &str = "/bitrix/admin/iblock_edit.php?type=catalog&lang=ru&admin=Y";

/// The same infoblock written by hand.
const BY_HAND: &str = r##"
[iblock]
code = "products"
name = "Products"
type_id = "catalog"
url_list = "#SITE_DIR#/catalog/"
url_section = "#SITE_DIR#/catalog/#SECTION_CODE_PATH#/"
url_element = "#SITE_DIR#/catalog/#SECTION_CODE_PATH#/#ELEMENT_CODE#/"
page_size = 12
seo_element_title = "{=this.Name} — buy"
code_unique = true
rest = true
required_fields = ["PREVIEW_TEXT"]

[[property]]
code = "BRAND"
name = "Brand"
type = "string"
filterable = true

[[property]]
code = "COLOR"
name = "Color"
type = "enum"
multiple = true
values = ["red", "blue"]
"##;

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn iblock_form(extra: &[(&str, &str)]) -> String {
    let mut pairs = vec![
        ("IBLOCK_TYPE_ID", "catalog"),
        ("NAME", "Products"),
        ("LIST_PAGE_URL", "#SITE_DIR#/catalog/"),
        (
            "SECTION_PAGE_URL",
            "#SITE_DIR#/catalog/#SECTION_CODE_PATH#/",
        ),
        (
            "DETAIL_PAGE_URL",
            "#SITE_DIR#/catalog/#SECTION_CODE_PATH#/#ELEMENT_CODE#/",
        ),
        ("PAGE_SIZE", "12"),
        ("FILTER_URLS", "short"),
        ("ELEMENT_META_TITLE", "{=this.Name} — buy"),
        ("REQ_PREVIEW_TEXT", "N"),
        ("REQ_PREVIEW_TEXT", "Y"),
        ("REQ_CODE", "N"),
        ("CODE_UNIQUE", "N"),
        ("CODE_UNIQUE", "Y"),
        ("REST_ON", "Y"),
        ("P_COUNT", "4"),
        ("P0_CODE", "BRAND"),
        ("P0_NAME", "Brand"),
        ("P0_TYPE", "string"),
        ("P0_FILTERABLE", "Y"),
        ("P1_CODE", "COLOR"),
        ("P1_NAME", "Color"),
        ("P1_TYPE", "enum"),
        ("P1_MULTIPLE", "Y"),
        ("P1_VALUES", "red\r\nblue\r\n"),
        ("P2_CODE", ""),
        ("P2_NAME", ""),
    ];
    pairs.extend_from_slice(extra);
    form(&pairs)
}

async fn stored(db: &Db, code: &str) -> String {
    iblocks::by_code(db, code)
        .await
        .unwrap()
        .unwrap()
        .schema_json
}

#[tokio::test(flavor = "multi_thread")]
async fn iblock_from_admin_equals_iblock_from_file() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;

    // Type: the form, the settings/iblock_types.toml file, the menu item.
    let empty = admin.get(TYPE_EDIT).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    let bad = admin.submit(TYPE_EDIT, "ID=1x&NAME=&SORT=100").await;
    assert!(bad.body.contains("Type ID: ASCII letters"), "{}", bad.body);
    let saved = admin
        .submit(
            TYPE_EDIT,
            &form(&[
                ("ID", "catalog"),
                ("NAME", "Catalog"),
                ("SORT", "100"),
                ("SECTIONS", "N"),
                ("SECTIONS", "Y"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let types = std::fs::read_to_string(site.root().join("settings/iblock_types.toml")).unwrap();
    assert!(
        types.contains("id = \"catalog\"") && types.contains("Catalog"),
        "{types}"
    );
    let list = admin
        .get("/bitrix/admin/iblock_type_admin.php?lang=ru")
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("Catalog") && list.body.contains("iblock_admin.php"));

    // Infoblock: form errors do not write the file.
    let empty = admin.get(NEW_IBLOCK).await;
    assert_eq!(empty.status, StatusCode::OK, "{}", empty.body);
    let bad = admin
        .submit(NEW_IBLOCK, &iblock_form(&[("CODE", "news")]))
        .await;
    assert_eq!(bad.status, StatusCode::OK);
    assert!(
        bad.body.contains("Code &quot;news&quot; is already taken."),
        "{}",
        bad.body
    );
    let saved = admin
        .submit(
            NEW_IBLOCK,
            &iblock_form(&[("CODE", "products"), ("save", "Y")]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let path = site.root().join("schema/products.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let id = iblocks::by_code(&site.db, "products")
        .await
        .unwrap()
        .unwrap()
        .id;

    // The same infoblock by hand in another project: the schema and the database record match.
    let other = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(other.path().join("schema")).unwrap();
    std::fs::copy(
        site.root().join("bystrex.toml"),
        other.path().join("bystrex.toml"),
    )
    .unwrap();
    std::fs::write(other.path().join("schema/products.toml"), BY_HAND).unwrap();
    let by_hand = Project::load(other.path()).unwrap();
    let from_admin = Project::load(site.root()).unwrap();
    assert_eq!(
        from_admin.iblock("products"),
        by_hand.iblock("products"),
        "{text}"
    );
    let db = Db::memory().await.unwrap();
    iblocks::sync(&db, &by_hand.iblocks, &SiteDirs::default(), &[])
        .await
        .unwrap();
    assert_eq!(
        stored(&site.db, "products").await,
        stored(&db, "products").await
    );

    // The infoblock is visible in the type menu and the infoblock list; elements open.
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Products"), "{}", desk.body);
    let iblocks_page = admin
        .get("/bitrix/admin/iblock_admin.php?type=catalog&lang=ru")
        .await;
    assert!(
        iblocks_page.body.contains("Products"),
        "{}",
        iblocks_page.body
    );
    let elements = admin
        .get(&format!(
            "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID={id}&type=catalog&lang=ru"
        ))
        .await;
    assert_eq!(elements.status, StatusCode::OK, "{}", elements.body);

    // A hand edit is visible in the form: the file is the source of truth.
    std::fs::write(&path, text.replace("Products", "Shop products")).unwrap();
    let edit = format!("{NEW_IBLOCK}&ID={id}");
    let page = admin.get(&edit).await;
    assert!(page.body.contains("Shop products"), "{}", page.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn destructive_change_needs_confirmation_and_delete() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    std::fs::write(site.root().join("schema/products.toml"), BY_HAND).unwrap();
    site.state.reload().await.unwrap();
    let id = iblocks::by_code(&site.db, "products")
        .await
        .unwrap()
        .unwrap()
        .id;
    let mut fields = Map::new();
    fields.insert("IBLOCK_ID".into(), json!(id));
    fields.insert("NAME".into(), json!("Sneakers"));
    fields.insert("PREVIEW_TEXT".into(), json!("Light"));
    fields.insert("PROPERTY_VALUES".into(), json!({"BRAND": "North"}));
    let element = site
        .state
        .save_element(None, fields)
        .await
        .unwrap()
        .unwrap();

    // Deleting a property with values: a warning first, the file does not change.
    let edit = format!("{NEW_IBLOCK}&ID={id}");
    let page = admin.get(&edit).await;
    assert!(page.body.contains("BRAND"), "{}", page.body);
    let drop_brand = iblock_form(&[("P0_DEL", "N"), ("P0_DEL", "Y"), ("save", "Y")]);
    let warned = admin.submit(&edit, &drop_brand).await;
    assert_eq!(warned.status, StatusCode::OK, "{}", warned.body);
    assert!(
        warned.body.contains("Property BRAND is being deleted"),
        "{}",
        warned.body
    );
    assert!(warned.body.contains("CONFIRM_DESTRUCTIVE"));
    let text = std::fs::read_to_string(site.root().join("schema/products.toml")).unwrap();
    assert!(text.contains("BRAND"));

    let confirmed = admin
        .submit(&edit, &format!("{drop_brand}&CONFIRM_DESTRUCTIVE=Y"))
        .await;
    assert_eq!(
        confirmed.status,
        StatusCode::SEE_OTHER,
        "{}",
        confirmed.body
    );
    let text = std::fs::read_to_string(site.root().join("schema/products.toml")).unwrap();
    assert!(!text.contains("BRAND"), "{text}");
    let row = elements::by_id(&site.db, element).await.unwrap().unwrap();
    assert!(!row.props_map().contains_key("BRAND"));

    // "Read" permission on the module: settings are visible, saving is not allowed.
    let readers = groups::save(
        &site.db,
        None,
        &GroupInput {
            name: "Schema readers".into(),
            active: true,
            sort: 100,
            ..GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(
        &site.db,
        readers,
        &[("iblock".into(), "R".into()), ("main".into(), "R".into())],
    )
    .await
    .unwrap();
    site.user("reader", &[readers]).await;
    let mut reader = site.login("reader").await;
    assert_eq!(reader.get(&edit).await.status, StatusCode::OK);
    let denied = reader.submit(&edit, &iblock_form(&[("save", "Y")])).await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);

    // Deleting an infoblock: the file and the data.
    let list = "/bitrix/admin/iblock_admin.php?type=catalog&lang=ru&admin=Y";
    let gone = admin.submit(list, "row_action=delete:products").await;
    assert_eq!(gone.status, StatusCode::SEE_OTHER, "{}", gone.body);
    assert!(!site.root().join("schema/products.toml").exists());
    assert!(iblocks::by_code(&site.db, "products")
        .await
        .unwrap()
        .is_none());
    assert!(elements::by_id(&site.db, element).await.unwrap().is_none());
}
