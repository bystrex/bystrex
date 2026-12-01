#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The page "Properties" tab:
//! keywords, robots and custom properties are written to the front matter; bad names and
//! an attempt to escape the front matter with a line break do not pass.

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
async fn page_properties_from_admin() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let new = "/bitrix/admin/fileman_html_edit.php?lang=ru&new=Y&dir=%2F";
    admin.get(new).await;
    let saved = admin
        .submit(
            new,
            &form(&[
                ("FILENAME", "shipping.html"),
                ("TITLE", "Delivery"),
                ("LAYOUT", "page.html"),
                ("KEYWORDS", "delivery, terms"),
                ("ROBOTS", "noindex\n---\n{{ config }}"),
                ("PROPERTIES", "Show_Banner = Y\n\nphone = +7 000"),
                ("CONTENT", "<p>{{ page_props.show_banner }}</p>"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let path = site.root().join("pages/shipping.html");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("keywords: delivery, terms\n"), "{text}");
    assert!(
        text.contains("robots: noindex --- {{ config }}\n"),
        "{text}"
    );
    assert!(text.contains("property.show_banner: Y\n"), "{text}");
    assert!(text.contains("property.phone: +7 000\n"), "{text}");
    assert_eq!(text.matches("---\n").count(), 2, "{text}");

    let edit = "/bitrix/admin/fileman_html_edit.php?lang=ru&path=pages%2Fshipping.html";
    let opened = admin.get(edit).await;
    assert!(opened.body.contains("show_banner = Y"), "{}", opened.body);

    let mut guest = site.client();
    let shown = guest.get("/shipping/").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
    assert!(
        shown
            .body
            .contains("<meta name=\"keywords\" content=\"delivery, terms\">"),
        "{}",
        shown.body
    );
    assert!(shown.body.contains("<p>Y</p>"), "{}", shown.body);
    // A property value is text: the template engine does not execute it.
    assert!(
        shown
            .body
            .contains("<meta name=\"robots\" content=\"noindex --- {{ config }}\">"),
        "{}",
        shown.body
    );

    // Bad names, title as a property and a duplicate are errors, the file stays as it was.
    for bad in ["a b = x", "title = x", "x = 1\nX = 2", "no equals sign"] {
        let refused = admin
            .submit(
                edit,
                &form(&[
                    ("TITLE", "Delivery"),
                    ("CONTENT", "<p>x</p>"),
                    ("PROPERTIES", bad),
                    ("save", "Y"),
                ]),
            )
            .await;
        assert_eq!(refused.status, StatusCode::OK, "{bad}: {}", refused.body);
        assert!(refused.body.contains("Propert"), "{bad}: {}", refused.body);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "{bad}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn folder_properties_from_admin() {
    let site = TestSite::new().await;
    std::fs::create_dir_all(site.root().join("pages/help")).unwrap();
    std::fs::write(
        site.root().join("pages/help/faq.html"),
        "---\ntitle: Questions\n---\n<p>{{ dir_props.phone }}</p>",
    )
    .unwrap();
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let list = admin
        .get("/bitrix/admin/fileman_admin.php?lang=ru&path=%2Fhelp")
        .await;
    assert!(list.body.contains("Section properties"), "{}", list.body);

    let folder = "/bitrix/admin/fileman_folder.php?lang=ru&path=%2Fhelp%2F";
    let opened = admin.get(folder).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    let saved = admin
        .submit(
            folder,
            &form(&[
                ("NAME", "Help <b>"),
                ("DESCRIPTION", "Answers to questions"),
                ("PROPERTIES", "phone = +7 000"),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let path = site.root().join("pages/help/_section.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("name = \"Help <b>\""), "{text}");

    let mut guest = site.client();
    let shown = guest.get("/help/faq/").await;
    assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
    for part in [
        "<meta name=\"description\" content=\"Answers to questions\">",
        "<p>+7 000</p>",
        "Help &lt;b&gt;</a>",
    ] {
        assert!(shown.body.contains(part), "{part}\n{}", shown.body);
    }

    // Escaping pages/, a nonexistent folder, a folder link: no such page.
    #[cfg(unix)]
    std::os::unix::fs::symlink(site.root().join("menu"), site.root().join("pages/linked")).unwrap();
    for bad in ["%2F..%2F", "%2Fnope%2F", "%2F.git%2F", "%2Flinked%2F"] {
        let reply = admin
            .get(&format!(
                "/bitrix/admin/fileman_folder.php?lang=ru&path={bad}"
            ))
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{bad}: {}", reply.body);
    }
    assert!(!site.root().join("menu/_section.toml").exists());

    // Without write permission: refused, the file stays as it was.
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
    let seen = viewer.get(folder).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    let refused = viewer
        .submit(folder, &form(&[("NAME", "Foreign"), ("save", "Y")]))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    // An empty section means no file.
    let cleared = admin
        .submit(folder, &form(&[("NAME", " "), ("save", "Y")]))
        .await;
    assert_eq!(cleared.status, StatusCode::SEE_OTHER, "{}", cleared.body);
    assert!(!path.exists());
}
