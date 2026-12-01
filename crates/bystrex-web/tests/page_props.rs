#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Page and section properties, Bitrix's `.section.php`:
//! inheritance from folders, SEO,
//! the navigation chain by section names, and foreign input in them.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn properties_inherit_from_folders() {
    let site = TestSite::new().await;
    put(
        &site,
        "pages/_section.toml",
        "[properties]\nkeywords = \"common\"\nrobots = \"index, follow\"\n",
    );
    put(
        &site,
        "pages/company/_section.toml",
        "name = \"Company\"\n[properties]\nkeywords = \"about us\"\ntag = \"section\"\n",
    );
    put(
        &site,
        "pages/company/team.html",
        "---\ntitle: Team\nproperty.tag: page\n---\n\
         <p id=\"props\">{{ page_props.tag }}|{{ dir_props.tag }}|{{ page.props.keywords }}</p>",
    );
    put(
        &site,
        "pages/company/quiet.html",
        "---\ntitle: Quiet\nproperty.not_show_nav_chain: Y\nrobots: noindex\n---\n<p>quiet</p>",
    );
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/company/team/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(
        body.contains("<p id=\"props\">page|section|about us</p>"),
        "{body}"
    );
    assert!(
        body.contains("<meta name=\"keywords\" content=\"about us\">"),
        "{body}"
    );
    assert!(
        body.contains("<meta name=\"robots\" content=\"index, follow\">"),
        "{body}"
    );
    // The chain: "Home", the section name with a link, the page without a link.
    let nav = body.split("Breadcrumbs").nth(1).unwrap_or_default();
    let nav = nav.split("</nav>").next().unwrap_or_default();
    let home = nav.find("href=\"/\"").expect("home");
    let company = nav.find("href=\"/company/\">Company</a>").expect("section");
    let team = nav.find("<span>Team</span>").expect("page");
    assert!(home < company && company < team, "{nav}");

    let reply = get(&state, "/company/quiet/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("Breadcrumbs"), "{}", reply.body);
    assert!(
        reply
            .body
            .contains("<meta name=\"robots\" content=\"noindex\">"),
        "{}",
        reply.body
    );
}

/// Foreign properties and sections: values are escaped, a bad section file is
/// remark BX403, not a crash; malformed property names are not accepted.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_properties_are_contained() {
    let site = TestSite::new().await;
    put(
        &site,
        "pages/evil/_section.toml",
        "name = \"<script>alert(1)</script>\"\n[properties]\n\
         keywords = \"\\\"><script>alert(2)</script>\"\n",
    );
    put(
        &site,
        "pages/evil/page.html",
        "---\ntitle: Evil\n---\n<p id=\"v\">{{ page_props.keywords }}</p>",
    );
    put(&site, "pages/broken/_section.toml", "name = [\n");
    put(
        &site,
        "pages/broken/odd/_section.toml",
        "[properties]\n\"a b\" = \"x\"\n",
    );
    put(
        &site,
        "pages/broken/x.html",
        "---\ntitle: X\n---\n<p>intact</p>",
    );
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/evil/page/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("<script>alert"), "{}", reply.body);
    assert!(
        reply.body.contains("&lt;script&gt;alert(1)"),
        "{}",
        reply.body
    );

    let reply = get(&state, "/broken/x/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(reply.body.contains("intact"), "{}", reply.body);

    let (_, diags) = bystrex_core::Project::load_lenient(site.root());
    let bad: Vec<_> = diags.iter().filter(|d| d.code == "BX403").collect();
    assert_eq!(bad.len(), 2, "{diags:?}");
}
