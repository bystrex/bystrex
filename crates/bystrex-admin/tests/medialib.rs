#![allow(clippy::unwrap_used, clippy::expect_used)]
//! "Content → Media library": file upload with a content type check,
//! collections, the file card, deletion; the site serves the file at `/upload/…`.

mod common;

use axum::http::StatusCode;
use bystrex_db::groups;
use bystrex_db::media::{self, Query};
use common::{enc, TestSite};

const LIST: &str = "/bitrix/admin/fileman_medialib_admin.php?lang=ru";
const UPLOAD: &str = "/bitrix/admin/fileman_medialib_upload.php?lang=ru";
const COLLECTION: &str = "/bitrix/admin/fileman_medialib_collection_edit.php?lang=ru";

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    d.extend(w.to_be_bytes());
    d.extend(h.to_be_bytes());
    d.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    d
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_browse_edit_delete() {
    let site = TestSite::new().await;
    // The library from scratch: without the file from the migration fixture.
    media::delete(&site.db, &site.root().join("data/upload"), 1)
        .await
        .unwrap();
    site.user("admin", &[groups::ADMINS]).await;
    let mut admin = site.login("admin").await;
    let desk = admin.get("/bitrix/admin/").await;
    assert!(desk.body.contains("Media library"), "{}", desk.body);

    // A collection.
    admin.get(COLLECTION).await;
    let made = admin
        .submit(
            COLLECTION,
            &format!("NAME={}&SORT=100&save=Y", enc("Office")),
        )
        .await;
    assert_eq!(made.status, StatusCode::SEE_OTHER, "{}", made.body);
    let office = media::collections(&site.db).await.unwrap()[0].0.id;

    // Upload: an image is accepted, HTML posing as an image is not.
    admin.get(UPLOAD).await;
    let image = png(640, 480);
    let reply = admin
        .upload(
            UPLOAD,
            &[("COLLECTION_ID", &office.to_string()), ("save", "Y")],
            &[
                ("FILE", "Our office.png", &image),
                ("FILE", "evil.png", b"<html><script>alert(1)</script>"),
            ],
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("does not look like a .png file"),
        "{}",
        reply.body
    );
    assert!(reply.body.contains("Uploaded: 1"), "{}", reply.body);
    let items = media::list(&site.db, &Query::default(), 10, 0)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!((item.width, item.height), (Some(640), Some(480)));
    assert_eq!(item.collection_id, Some(office));
    assert!(item.path.starts_with("medialibrary/") && item.path.ends_with("-our-office.png"));
    let on_disk = site.root().join("data/upload").join(&item.path);
    assert_eq!(std::fs::read(&on_disk).unwrap(), image);

    // Uploading the same content again does not create a second file.
    admin.get(UPLOAD).await;
    let again = admin
        .upload(UPLOAD, &[("save", "Y")], &[("FILE", "copy.png", &image)])
        .await;
    assert!(
        again.body.contains("Already in the library: 1"),
        "{}",
        again.body
    );
    assert_eq!(media::count(&site.db, &Query::default()).await.unwrap(), 1);

    // The list with a collection filter and search; the site serves the file.
    let list = admin.get(&format!("{LIST}&COLLECTION_ID={office}")).await;
    assert!(list.body.contains("Our office.png"), "{}", list.body);
    let none = admin.get(&format!("{LIST}&COLLECTION_ID=0")).await;
    assert!(!none.body.contains("Our office.png"));
    let found = admin.get(&format!("{LIST}&q={}", enc("office"))).await;
    assert!(found.body.contains("Our office.png"));
    let served = admin.get(&item.url()).await;
    assert_eq!(served.status, StatusCode::OK);

    // The card: name, keywords, moving out of a collection.
    let edit = format!(
        "/bitrix/admin/fileman_medialib_item_edit.php?lang=ru&ID={}",
        item.id
    );
    let card = admin.get(&edit).await;
    assert!(card.body.contains("640×480"), "{}", card.body);
    let saved = admin
        .submit(
            &edit,
            &format!(
                "NAME={}&COLLECTION_ID=&KEYWORDS={}&save=Y",
                enc("Facade"),
                enc("building, entrance")
            ),
        )
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let changed = media::get(&site.db, item.id).await.unwrap().unwrap();
    assert_eq!(
        (changed.name.as_str(), changed.collection_id),
        ("Facade", None)
    );
    let by_keyword = admin.get(&format!("{LIST}&q={}", enc("entrance"))).await;
    assert!(by_keyword.body.contains("Facade"));

    // An element "file" property takes an address from the media library.
    let schema = site.root().join("schema/news.toml");
    let mut text = std::fs::read_to_string(&schema).unwrap();
    text.push_str("\n[[property]]\ncode = \"PHOTO\"\nname = \"Photo\"\ntype = \"file\"\n");
    std::fs::write(&schema, text).unwrap();
    site.state.reload().await.unwrap();
    let element = "/bitrix/admin/iblock_element_edit.php?IBLOCK_ID=3&type=news&lang=ru";
    let form = admin.get(element).await;
    assert!(form.body.contains("bx-media-PROP"), "{}", form.body);
    assert!(form.body.contains("-our-office.png"), "{}", form.body);
    let photo = enc("PROP[PHOTO][]");
    let body = |value: &str| {
        format!(
            "ACTIVE=Y&NAME={}&CODE=s-foto&SORT=10&{photo}={}&apply=Y",
            enc("With a photo"),
            enc(value)
        )
    };
    let saved = admin.submit(element, &body("javascript:alert(1)")).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let location = saved.location.unwrap();
    let id: i64 = location
        .split("&ID=")
        .nth(1)
        .and_then(|rest| rest.split('&').next())
        .unwrap()
        .parse()
        .unwrap();
    let props = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap()
        .props_map();
    assert!(
        props.get("PHOTO").is_none_or(|v| v == "" || v.is_null()),
        "a non-file address is not saved: {props:?}"
    );
    admin.get(&location).await;
    let again = admin.submit(&location, &body(&item.url())).await;
    assert_eq!(again.status, StatusCode::SEE_OTHER, "{}", again.body);
    let props = bystrex_db::elements::by_id(&site.db, id)
        .await
        .unwrap()
        .unwrap()
        .props_map();
    assert_eq!(props["PHOTO"], item.url().as_str());

    // Viewing without write permission: the list is visible, upload is closed.
    let viewers = groups::save(
        &site.db,
        None,
        &groups::GroupInput {
            name: "Media: view".into(),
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
    let seen = viewer.get(LIST).await;
    assert_eq!(seen.status, StatusCode::OK);
    assert!(!seen.body.contains("Upload files"));
    assert_eq!(viewer.get(UPLOAD).await.status, StatusCode::FORBIDDEN);

    // Deleting a collection keeps the files; deleting a file removes it from disk.
    let collections = "/bitrix/admin/fileman_medialib_collections.php?lang=ru";
    admin.get(collections).await;
    admin
        .submit(collections, &format!("row_action=delete:{office}"))
        .await;
    assert!(media::collections(&site.db).await.unwrap().is_empty());
    admin.get(LIST).await;
    let removed = admin
        .submit(LIST, &format!("row_action=delete:{}", item.id))
        .await;
    assert_eq!(removed.status, StatusCode::SEE_OTHER);
    assert!(!on_disk.exists());
    assert_eq!(media::count(&site.db, &Query::default()).await.unwrap(), 0);
}
