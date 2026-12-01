#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The element form "SEO" tab: own META TITLE,
//! DESCRIPTION and "Element title" (`IPROPERTY_TEMPLATES`) are saved,
//! shown escaped in the form and not lost when editing without them; an empty
//! value returns the infoblock template.

mod common;

use axum::http::StatusCode;
use bystrex_db::{elements, groups};
use common::{enc, TestSite};

const LIST: &str = "/bitrix/admin/iblock_element_admin.php?IBLOCK_ID=3&type=news&lang=ru";
const EDIT: &str = "/bitrix/admin/iblock_element_edit.php?IBLOCK_ID=3&type=news&lang=ru&ID=85";

fn seo(title: &str, description: &str, h1: &str, keywords: &str) -> String {
    format!(
        "IPROPERTY_TEMPLATES%5BELEMENT_META_TITLE%5D={}\
         &IPROPERTY_TEMPLATES%5BELEMENT_META_DESCRIPTION%5D={}\
         &IPROPERTY_TEMPLATES%5BELEMENT_PAGE_TITLE%5D={}\
         &IPROPERTY_TEMPLATES%5BELEMENT_META_KEYWORDS%5D={}",
        enc(title),
        enc(description),
        enc(h1),
        enc(keywords)
    )
}

#[tokio::test]
async fn element_seo_is_saved_kept_and_cleared() {
    let site = TestSite::new().await;
    site.user("editor", &[groups::ADMINS]).await;
    let mut client = site.login("editor").await;
    let form = client.get(EDIT).await;
    assert_eq!(form.status, StatusCode::OK);
    for label in [
        "META TITLE",
        "META KEYWORDS",
        "META DESCRIPTION",
        "Element heading",
    ] {
        assert!(form.body.contains(label), "{label}");
    }

    let evil = "Results \"><script>alert(1)</script>";
    let body = format!(
        "ACTIVE=Y&NAME={}&CODE=year-in-review&{}&save=Y",
        enc("Year in review"),
        seo(
            &format!("  {evil}  "),
            "The year in brief",
            "Results: 2025",
            "results, \"><b>year"
        )
    );
    let saved = client.submit(EDIT, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let el = elements::by_id(&site.db, 85).await.unwrap().unwrap();
    assert_eq!(el.seo_title.as_deref(), Some(evil));
    assert_eq!(el.seo_description.as_deref(), Some("The year in brief"));
    assert_eq!(el.seo_h1.as_deref(), Some("Results: 2025"));
    assert_eq!(el.seo_keywords.as_deref(), Some("results, \"><b>year"));

    // On the site it goes into <meta name="keywords">, escaped.
    let public = client.get(el.url.as_deref().unwrap()).await;
    assert_eq!(public.status, StatusCode::OK, "{}", public.body);
    assert!(
        public
            .body
            .contains("<meta name=\"keywords\" content=\"results, &quot;&gt;&lt;b&gt;year\">"),
        "{}",
        public.body
    );

    // Escaped in the form.
    let form = client.get(EDIT).await;
    assert!(!form.body.contains("<script>alert(1)"), "{}", form.body);
    assert!(
        form.body.contains("Results &quot;&gt;&lt;script&gt;"),
        "{}",
        form.body
    );

    // A group action does not touch SEO.
    client.get(LIST).await;
    let reply = client.submit(LIST, "row_action=deactivate%3A85").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.body);
    let el = elements::by_id(&site.db, 85).await.unwrap().unwrap();
    assert!(!el.active);
    assert_eq!(el.seo_h1.as_deref(), Some("Results: 2025"));

    // Empty fields go back to the infoblock template.
    client.get(EDIT).await;
    let body = format!(
        "ACTIVE=Y&NAME={}&CODE=year-in-review&{}&save=Y",
        enc("Year in review"),
        seo(" ", "", "", "")
    );
    let saved = client.submit(EDIT, &body).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER, "{}", saved.body);
    let el = elements::by_id(&site.db, 85).await.unwrap().unwrap();
    assert_eq!(
        (el.seo_title, el.seo_description, el.seo_h1, el.seo_keywords),
        (None, None, None, None)
    );
}
