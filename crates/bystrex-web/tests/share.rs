#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The `bx:main.share` block on a detail page: service
//! links from the site's `base_url`, encoded values, no scripts.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

const DETAIL: &str = "{{ block(\"bx:news.detail\", IBLOCK_ID=\"news\", ELEMENT_CODE=\"itogi-goda\"";

async fn page(args: &str) -> String {
    let site = TestSite::new().await;
    site.write(
        "pages/kartochka.html",
        &format!("---\ntitle: Card\n---\n{DETAIL}{args}) }}}}"),
    );
    let state = site.state(Mode::Dev).await;
    let page = get(&state, "/kartochka/").await;
    assert_eq!(page.status, StatusCode::OK, "{args}: {}", page.body);
    page.body
}

#[tokio::test(flavor = "multi_thread")]
async fn detail_shows_share_links_only_with_use_share() {
    let off = page("").await;
    assert!(!off.contains("news-detail-share"), "{off}");
    let lower = page(", USE_SHARE=\"y\"").await;
    assert!(!lower.contains("news-detail-share"), "{lower}");

    let on = page(", USE_SHARE=\"Y\"").await;
    assert!(on.contains("<div class=\"news-detail-share\">"), "{on}");
    assert!(on.contains("<details id=\"share-dialog1\""), "{on}");
    assert!(on.contains(" open>"), "{on}");
    // The detail page address is absolute, from the sample site's `base_url`, encoded.
    assert!(
        on.contains(
            "https://www.facebook.com/sharer/sharer.php?u=http%3A%2F%2Flocalhost%3A8080%2F"
        ),
        "{on}"
    );
    // The sample site is English: `vk` and `mailru` are only in the default list of a Russian site.
    for code in ["facebook", "twitter", "lj"] {
        assert!(on.contains(&format!("<a class=\"{code}\"")), "{code}: {on}");
    }
    assert!(!on.contains("<a class=\"vk\""), "{on}");
    assert!(!on.contains("onclick"), "{on}");

    let some = page(", USE_SHARE=\"Y\", SHARE_HIDE=\"Y\", SHARE_HANDLERS=[\"vk\"]").await;
    assert!(!some.contains(" open>"), "{some}");
    assert!(some.contains("<a class=\"vk\""), "{some}");
    assert!(!some.contains("<a class=\"facebook\""), "{some}");
}

/// The address and title from parameters do not escape the attribute and do not replace
/// the link host: `//foreign.host` and `javascript:` are paths of this site.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_share_params_stay_inside_links() {
    let site = TestSite::new().await;
    site.write(
        "pages/share.html",
        "---\ntitle: Links\n---\n\
         {{ block(\"bx:main.share\", PAGE_URL=\"//evil.test/x\", PAGE_TITLE='\"><script>alert(1)</script>', \
         HANDLERS=[\"facebook\"], SHORTEN_URL_LOGIN=\"x\") }}\
         {{ block(\"bx:main.share\", PAGE_URL=\"javascript:alert(1)\", HANDLERS=[\"vk\"]) }}\
         {{ block(\"bx:main.share\", PAGE_URL=\"\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let page = get(&state, "/share/").await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.body);
    let body = &page.body;
    assert!(!body.contains("<script>alert"), "{body}");
    assert!(
        body.contains("sharer.php?u=http%3A%2F%2Flocalhost%3A8080%2Fevil%2Etest%2Fx"),
        "{body}"
    );
    assert!(
        body.contains("share.php?url=http%3A%2F%2Flocalhost%3A8080%2Fjavascript%3Aalert%281%29"),
        "{body}"
    );
    assert!(!body.contains("href=\"javascript"), "{body}");
    assert!(body.contains("id=\"share-dialog2\""), "{body}");
    assert!(
        body.contains("<p class=\"errortext\">The page address is not set</p>"),
        "{body}"
    );
}

/// A typo in the block name is visible in `bystrex check`, even in a branch the
/// trial render does not run.
#[tokio::test(flavor = "multi_thread")]
async fn check_warns_about_unknown_block() {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/share-typo.html",
        "<p>\n{% if false %}{{ block(\"bx:main.shar\", PAGE_URL=\"/\") }}{% endif %}\
         {{ block(\"bitrix:main.share\", PAGE_URL=\"/\") }}</p>",
    );
    let check = bystrex_web::check(site.root()).await;
    let found: Vec<_> = check
        .diagnostics
        .iter()
        .filter(|d| d.code == "BX508")
        .collect();
    assert_eq!(found.len(), 1, "{:#?}", check.diagnostics);
    assert!(found[0].file.ends_with("share-typo.html"));
    assert_eq!(found[0].line, Some(2));
    assert!(found[0].message.contains("bx:main.shar"));
}
