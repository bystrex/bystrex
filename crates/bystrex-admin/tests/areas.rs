#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Include areas from edit mode: the "Edit area" frame,
//! the area file editor in the admin, returning to the site page. Attacks: foreign
//! files and escaping the folder, a file system link, permissions, the session key,
//! a redirect to a foreign site, broken markup.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use common::{enc, Client, TestSite};

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

const EDITOR: &str = "/bitrix/admin/fileman_html_edit.php";

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// The "Edit area" link from a frame on the page.
fn area_link(body: &str) -> String {
    let at = body
        .find("Edit area")
        .unwrap_or_else(|| panic!("no area frame: {body}"));
    let start = body[..at].rfind("href=\"").unwrap() + 6;
    let end = start + body[start..].find('"').unwrap();
    body[start..end].replace("&amp;", "&")
}

/// A page with areas, created through the admin so the site reloads its pages.
async fn zone_page(admin: &mut Client) {
    let new = format!("{EDITOR}?lang=ru&new=Y&dir=%2F");
    admin.get(&new).await;
    let body = "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"/include/phone.php\") }}\
                {{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"/local/templates/main/include_areas/hours.php\") }}";
    let saved = admin
        .submit(
            &new,
            &form(&[
                ("FILENAME", "zone.html"),
                ("TITLE", "Contacts"),
                ("CONTENT", body),
                ("save", "Y"),
            ]),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn area_is_edited_from_the_site() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    put(
        &site,
        "areas/include/phone.html",
        "<b class=\"phone\">100-200</b>",
    );
    put(
        &site,
        "local/templates/main/include_areas/hours.html",
        "<i class=\"hours\">9–18</i>",
    );
    let mut admin = site.login("admin").await;
    zone_page(&mut admin).await;

    // A guest sees the area without a frame.
    let guest = site.client().get("/zone/?bitrix_include_areas=Y").await;
    assert!(guest.body.contains("100-200"), "{}", guest.body);
    assert!(!guest.body.contains("Edit area"), "{}", guest.body);

    let session = admin.cookie.clone();
    let page = admin.get("/zone/?bitrix_include_areas=Y").await;
    admin.cookie = session;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    assert_eq!(page.body.matches("Edit area").count(), 2, "{}", page.body);
    let link = area_link(&page.body);
    assert!(
        link.contains("path=areas%2Finclude%2Fphone%2Ehtml"),
        "{link}"
    );
    assert!(link.contains("back=%2Fzone%2F"), "{link}");

    let opened = admin.get(&link).await;
    assert_eq!(opened.status, StatusCode::OK, "{}", opened.body);
    assert!(opened.body.contains("100-200"), "{}", opened.body);
    let new = "<b class=\"phone\">300-400</b>{{ block(\"bx:menu\", name=\"top\") }}";
    let saved = admin
        .submit(&link, &form(&[("CONTENT", new), ("save", "Y")]))
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert_eq!(saved.location.as_deref(), Some("/zone/"));
    assert_eq!(
        std::fs::read_to_string(site.root().join("areas/include/phone.html")).unwrap(),
        new
    );
    let session = admin.cookie.clone();
    let page = admin.get("/zone/?bitrix_include_areas=Y").await;
    admin.cookie = session;
    assert!(page.body.contains("300-400"), "{}", page.body);
    // A block inside an area is edited in the area file.
    assert!(
        page.body.contains("file=areas%2Finclude%2Fphone%2Ehtml"),
        "{}",
        page.body
    );

    // A template folder area uses the same editor.
    let tpl = format!(
        "{EDITOR}?lang=ru&path={}",
        enc("local/templates/main/include_areas/hours.html")
    );
    let applied = admin
        .submit(&tpl, &form(&[("CONTENT", "<i>10–19</i>"), ("apply", "Y")]))
        .await;
    assert_eq!(applied.status, StatusCode::SEE_OTHER, "{}", applied.body);
    assert!(applied.location.unwrap().contains("saved=Y"));
    let guest = site.client().get("/zone/").await;
    assert!(guest.body.contains("<i>10–19</i>"), "{}", guest.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_area_edits_are_refused() {
    let site = TestSite::new().await;
    site.user("admin", &[groups::ADMINS]).await;
    put(&site, "areas/include/phone.html", "PHONE");
    let mut admin = site.login("admin").await;
    let config = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    admin
        .get(&format!(
            "{EDITOR}?lang=ru&path=areas%2Finclude%2Fphone.html"
        ))
        .await;

    // Not an area: settings, escaping the folder, site and component template, a hidden file.
    #[cfg(unix)]
    std::os::unix::fs::symlink(site.root().join("pages"), site.root().join("areas/pages")).unwrap();
    for bad in [
        "bystrex.toml",
        "areas/../bystrex.toml",
        "areas/include/../../bystrex.toml",
        "/etc/passwd",
        "local/templates/main/layout.html",
        "local/templates/main/components/bx/menu/top/template.html",
        "areas/include/.phone.html",
        "areas/pages/index.html",
        "areas/include/missing.html",
    ] {
        let url = format!("{EDITOR}?lang=ru&path={}", enc(bad));
        let reply = admin
            .submit(&url, &form(&[("CONTENT", "OWNED"), ("save", "Y")]))
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "{bad}: {}", reply.body);
    }
    assert_eq!(
        std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap(),
        config
    );
    assert!(
        !std::fs::read_to_string(site.root().join("pages/index.html"))
            .unwrap()
            .contains("OWNED")
    );

    let url = format!(
        "{EDITOR}?lang=ru&path={}&back={}",
        enc("areas/include/phone.html"),
        enc("//evil.example/")
    );
    admin.get(&url).await;
    // Not saved without the session key.
    let forged = admin
        .post(&url, &form(&[("CONTENT", "FORGED"), ("save", "Y")]))
        .await;
    assert_ne!(forged.status, StatusCode::SEE_OTHER, "{}", forged.body);
    // Broken markup is not written.
    let broken = admin
        .submit(&url, &form(&[("CONTENT", "{% if %}"), ("save", "Y")]))
        .await;
    assert!(
        broken.body.contains("Content markup error"),
        "{}",
        broken.body
    );
    // A foreign return address is not used.
    let saved = admin
        .submit(&url, &form(&[("CONTENT", "NEW"), ("save", "Y")]))
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    assert!(
        !saved.location.as_deref().unwrap().contains("evil"),
        "{:?}",
        saved.location
    );
    assert_eq!(
        std::fs::read_to_string(site.root().join("areas/include/phone.html")).unwrap(),
        "NEW"
    );

    // "View" permission: the form opens, saving is not allowed.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Files: view".into(),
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
    let seen = viewer.get(&url).await;
    assert_eq!(seen.status, StatusCode::OK, "{}", seen.body);
    let denied = viewer
        .submit(&url, &form(&[("CONTENT", "VIEWER"), ("save", "Y")]))
        .await;
    assert_eq!(denied.status, StatusCode::FORBIDDEN);
    // A guest goes to the login form, not to the file.
    let guest = site.client().get(&url).await;
    assert!(!guest.body.contains("NEW"), "{}", guest.body);
    assert_eq!(
        std::fs::read_to_string(site.root().join("areas/include/phone.html")).unwrap(),
        "NEW"
    );
}
