#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A third-party module in the admin: menu, page, settings, permissions,
//! enabling and disabling; the Bitrix-style API from the module code.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups::{self, GroupInput};
use common::{enc, TestSite};
use serde_json::{json, Map};

const PAGE: &str = "/bitrix/admin/acme_hello_news.php";
const SETTINGS: &str = "/bitrix/admin/settings.php?mid=acme.hello&lang=ru";

#[tokio::test(flavor = "multi_thread")]
async fn module_menu_page_and_settings() {
    let site = TestSite::new().await;
    site.install_module("acme.hello").await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;

    // An item in the "Services" section and "Installed solutions" in "Marketplace".
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Services"), "{}", desk.body);
    assert!(desk.body.contains("acme_hello_news.php"));
    assert!(desk.body.contains("partner_modules.php"));

    // The module page: CIBlockElement.GetList with pagination and settings through COption.
    let list = admin.get(PAGE).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("Hello: news"), "{}", list.body);
    assert!(
        list.body.contains("bx-pager"),
        "the limit from settings is 2 rows"
    );

    // Settings: a required field, a number, the secret is not shown.
    let form = admin.get(SETTINGS).await;
    assert_eq!(form.status, StatusCode::OK, "{}", form.body);
    assert!(form
        .body
        .contains("Module settings &quot;Hello, world&quot;"));
    let bad = admin
        .submit(SETTINGS, "greeting=&stop_word=x&limit=abc&api_key=")
        .await;
    assert!(
        bad.body
            .contains("The &quot;Greeting&quot; field is not filled in."),
        "{}",
        bad.body
    );
    assert!(bad
        .body
        .contains("The &quot;Rows per page&quot; field must be a number."));
    let saved = admin
        .submit(
            SETTINGS,
            &format!(
                "greeting={}&stop_word=x&limit=50&api_key=s3cret",
                enc("Good day")
            ),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let values =
        std::fs::read_to_string(site.root().join("settings/modules/acme.hello.toml")).unwrap();
    assert!(
        values.contains("Good day") && !values.contains("s3cret"),
        "{values}"
    );
    let secrets =
        std::fs::read_to_string(site.root().join("data/secrets/acme.hello.toml")).unwrap();
    assert!(secrets.contains("s3cret"));
    let again = admin.get(SETTINGS).await;
    assert!(!again.body.contains("s3cret"));
    // An empty secret does not erase the saved one.
    admin
        .submit(SETTINGS, "greeting=A&stop_word=x&limit=50&api_key=")
        .await;
    let secrets =
        std::fs::read_to_string(site.root().join("data/secrets/acme.hello.toml")).unwrap();
    assert!(secrets.contains("s3cret"));

    let list = admin.get(PAGE).await;
    assert!(list.body.contains("A: news"), "{}", list.body);
    // The IBLOCK_CODE filter limits the selection to the allowed infoblock.
    assert!(list.body.contains("Year in review"));
    assert!(!list.body.contains("Site audit"));
    assert!(!list.body.contains("bx-pager"));
}

#[tokio::test(flavor = "multi_thread")]
async fn module_rights_and_post() {
    let site = TestSite::new().await;
    site.install_module("acme.hello").await;
    let viewers = groups::save(
        &site.db,
        None,
        &GroupInput {
            name: "Module readers".into(),
            active: true,
            sort: 100,
            ..GroupInput::default()
        },
    )
    .await
    .unwrap();
    groups::set_module_rights(&site.db, viewers, &[("acme.hello".into(), "R".into())])
        .await
        .unwrap();
    site.user("reader", &[viewers]).await;
    site.user("nobody", &[]).await;
    site.user("admin", &[groups::ADMINS]).await;

    // "View" permission: lets into the admin, the page is visible, settings and writes are not.
    let mut reader = site.login("reader").await;
    let list = reader.get(PAGE).await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    let desk = reader.get("/bitrix/admin/").await;
    assert!(desk.body.contains("acme_hello_news.php"));
    assert!(!desk.body.contains("mid=acme.hello"));
    assert_eq!(reader.get(SETTINGS).await.status, StatusCode::FORBIDDEN);
    let post = reader.submit(PAGE, "action=deactivate&ID=1").await;
    assert_eq!(post.status, StatusCode::FORBIDDEN);

    // Without module permission the admin cannot be entered.
    let mut nobody = site.login_any("nobody").await;
    let page = nobody.get(PAGE).await;
    assert!(page.status != StatusCode::OK || !page.body.contains("news"));

    // Full module permission, but writing to "news" is not declared in install/module.toml:
    // CIBlockElement.Update returns false, the text is in LAST_ERROR.
    let mut admin = site.login("admin").await;
    admin.get(PAGE).await;
    let id: i64 = sqlx::query_scalar(
        "SELECT MIN(e.id) FROM elements e JOIN iblocks i ON i.id = e.iblock_id WHERE i.code = 'news'",
    )
    .fetch_one(site.db.read())
    .await
    .unwrap();
    let done = admin
        .submit(PAGE, &format!("action=deactivate&ID={id}"))
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert!(
        done.body.contains("no access to infoblock"),
        "{}",
        done.body
    );
    let active: i64 = sqlx::query_scalar("SELECT active FROM elements WHERE id = ?1")
        .bind(id)
        .fetch_one(site.db.read())
        .await
        .unwrap();
    assert_eq!(active, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn bitrix_style_handler_and_toggle() {
    let site = TestSite::new().await;
    site.install_module("acme.hello").await;
    site.user("admin", &[groups::ADMINS]).await;
    let news: i64 = sqlx::query_scalar("SELECT id FROM iblocks WHERE code = 'news'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    let fields = |name: &str| {
        let mut f = Map::new();
        f.insert("IBLOCK_ID".into(), json!(news));
        f.insert("NAME".into(), json!(name));
        f
    };

    // AddEventHandler + APPLICATION.ThrowException cancel the add with a message.
    let refused = site.state.save_element(None, fields("Buy spam")).await;
    let message = refused.unwrap_err();
    assert!(
        message.contains("The name contains a forbidden word."),
        "{message}"
    );
    assert!(site
        .state
        .save_element(None, fields("Ordinary news"))
        .await
        .is_ok());

    // Disabling the module removes its handlers and pages.
    let mut admin = site.login("admin").await;
    let modules = admin.get("/bitrix/admin/partner_modules.php").await;
    assert!(
        modules.body.contains("Hello, world") && modules.body.contains("Running"),
        "{}",
        modules.body
    );
    let off = admin
        .submit(
            "/bitrix/admin/partner_modules.php",
            "row_action=disable:acme.hello",
        )
        .await;
    assert_eq!(off.status, StatusCode::SEE_OTHER, "{}", off.body);
    let config = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    assert!(config.contains("disabled = [\"acme.hello\"]"), "{config}");
    assert_eq!(admin.get(PAGE).await.status, StatusCode::NOT_FOUND);
    assert!(site
        .state
        .save_element(None, fields("More spam"))
        .await
        .is_ok());

    let modules = admin.get("/bitrix/admin/partner_modules.php").await;
    assert!(modules.body.contains("Disabled"));
    admin
        .submit(
            "/bitrix/admin/partner_modules.php",
            "row_action=enable:acme.hello",
        )
        .await;
    assert_eq!(admin.get(PAGE).await.status, StatusCode::OK);
    assert!(site
        .state
        .save_element(None, fields("Spam again"))
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn module_cannot_read_undeclared_iblock() {
    let site = TestSite::new().await;
    site.install_module("acme.hello").await;
    // A page that reads the "services" infoblock, which is not in [permissions].
    std::fs::write(
        site.root().join("local/modules/acme.hello/admin/spy.js"),
        r#"bystrex.admin.page("spy", () => {
             const rows = bystrex.iblock.list({ iblock: "services" });
             return { list: { title: "spy", columns: ["Name"], rows: rows.map((r) => ({ id: r.ID, cells: [r.NAME] })) } };
           });"#,
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let spy = admin.get("/bitrix/admin/acme_hello_spy.php").await;
    assert_eq!(
        spy.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        spy.body
    );
    assert!(spy.body.contains("no access to infoblock"), "{}", spy.body);
    assert!(!spy.body.contains("Site audit"));
}

#[tokio::test(flavor = "multi_thread")]
async fn module_without_mail_permission_cannot_send() {
    let site = TestSite::new().await;
    site.install_module("acme.hello").await;
    // The module's install/module.toml has no `mail = true`.
    std::fs::write(
        site.root().join("local/modules/acme.hello/admin/spam.js"),
        r#"bystrex.admin.page("spam", () => {
             bystrex.mail.send("FEEDBACK_FORM", { EMAIL_TO: "x@example.com" });
             return { list: { title: "spam", columns: [], rows: [] } };
           });"#,
    )
    .unwrap();
    site.state.reload().await.unwrap();
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let spam = admin.get("/bitrix/admin/acme_hello_spam.php").await;
    assert_eq!(spam.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(spam.body.contains("bystrex.mail.send"), "{}", spam.body);
    assert!(bystrex_db::mail::recent(&site.db, None, 10)
        .await
        .unwrap()
        .is_empty());
}
