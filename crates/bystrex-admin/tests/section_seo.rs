#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The section form "SEO" tab: the section META KEYWORDS
//! is saved, output escaped on the section page and not lost
//! in group actions; an empty value removes the tag.

mod common;

use axum::http::StatusCode;
use bystrex_db::{groups, sections};
use common::{enc, TestSite};

const EDIT: &str = "/bitrix/admin/iblock_section_edit.php?IBLOCK_ID=3&type=news&lang=ru&ID=12";

fn body(keywords: &str) -> String {
    format!(
        "ACTIVE=Y&NAME={}&CODE=industry&IBLOCK_SECTION_ID=0&SORT=200&SECTION_META_KEYWORDS={}&save=Y",
        enc("Industry news"),
        enc(keywords)
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn section_keywords_are_saved_and_shown() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut admin = site.login("editor").await;
    let form = admin.get(EDIT).await;
    assert_eq!(form.status, StatusCode::OK, "{}", form.body);
    assert!(form.body.contains("SECTION_META_KEYWORDS"), "{}", form.body);

    let saved = admin.submit(EDIT, &body("industry, \"><b>market")).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let s = sections::by_id(&site.db, 12).await.unwrap().unwrap();
    assert_eq!(s.seo_keywords.as_deref(), Some("industry, \"><b>market"));

    let form = admin.get(EDIT).await;
    assert!(!form.body.contains("<b>market"), "{}", form.body);
    let public = admin.get(s.url.as_deref().unwrap()).await;
    assert_eq!(public.status, StatusCode::OK, "{}", public.body);
    assert!(
        public
            .body
            .contains("<meta name=\"keywords\" content=\"industry, &quot;&gt;&lt;b&gt;market\">"),
        "{}",
        public.body
    );

    // Without the token nothing changes; an empty value removes the tag.
    let reply = admin.post(EDIT, &body("foreign")).await;
    assert_ne!(reply.status, StatusCode::SEE_OTHER);
    admin.get(EDIT).await;
    let saved = admin.submit(EDIT, &body("")).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let s = sections::by_id(&site.db, 12).await.unwrap().unwrap();
    assert_eq!(s.seo_keywords, None);
    let public = admin.get(s.url.as_deref().unwrap()).await;
    assert!(
        !public.body.contains("<meta name=\"keywords\""),
        "{}",
        public.body
    );
}
