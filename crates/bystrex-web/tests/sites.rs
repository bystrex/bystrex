#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Several sites in one project: the site is chosen by folder and domain, each site has
//! its own template, menus and infoblocks with `#SITE_DIR#` of its folder.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, get_with, TestSite};

const SITES: &str = r#"

[[site]]
id = "s2"
name = "English"
site_dir = "/en"
lang = "en"
template = "english"

[[site.template_rule]]
template = "print"
condition = "param"
value = "print=Y"

[[site]]
id = "s3"
name = "Wholesale"
domains = ["opt.example.com"]
template = "opt"
"#;

/// A simple template: shows which template and site rendered the page.
fn layout(mark: &str) -> String {
    format!(
        "<html lang=\"{{{{ site.lang }}}}\"><p>{mark} {{{{ site.id }}}} {{{{ site.dir }}}} {{{{ site.date_format }}}}</p>\
         {{{{ block(\"bx:menu\", name=\"top\") }}}}{{{{ content }}}}</html>"
    )
}

async fn two_sites() -> TestSite {
    let site = TestSite::new().await;
    let config = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    let text = text.replacen("[site]\n", "[[site]]\nid = \"s1\"\ndefault = true\n", 1);
    std::fs::write(&config, text + SITES).unwrap();
    for (template, mark) in [("english", "EN"), ("print", "PRINT"), ("opt", "OPT")] {
        let dir = site.root().join("local/templates").join(template);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("page.html"), layout(mark)).unwrap();
    }
    // Component templates shared by all sites are in local/templates/.default/.
    for component in ["menu", "iblock.list"] {
        let rel = format!("components/bx/{component}/.default/template.html");
        let to = site.root().join("local/templates/.default").join(&rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(site.root().join("local/templates/main").join(&rel), to).unwrap();
    }
    site.write(
        "local/templates/english/news_en.html",
        "<h1>{{ seo.h1 }}</h1><p>EN-LIST {{ iblock.url }}</p>",
    );
    std::fs::create_dir_all(site.root().join("pages/en")).unwrap();
    site.write("pages/en/index.html", "---\ntitle: Home\n---\n<p>Hello</p>");
    std::fs::create_dir_all(site.root().join("menu/s2")).unwrap();
    site.write(
        "menu/s2/top.toml",
        "[[item]]\ntitle = \"Home page\"\nurl = \"/en/\"\n",
    );
    site.write(
        "schema/news_en.toml",
        "[iblock]\ncode = \"news_en\"\nname = \"News\"\nsites = [\"s2\"]\n\
         url_list = \"#SITE_DIR#/news/\"\nurl_element = \"#SITE_DIR#/news/#ELEMENT_CODE#/\"\n\
         template_list = \"news_en.html\"\n",
    );
    site
}

#[tokio::test(flavor = "multi_thread")]
async fn site_by_dir_and_domain() {
    let site = two_sites().await;
    let state = site.state(Mode::Serve).await;

    // The default site: the main template and the shared menu.
    let main = get(&state, "/").await;
    assert_eq!(main.status, StatusCode::OK, "{}", main.body);
    assert!(main.body.contains("News"), "{}", main.body);
    assert!(!main.body.contains("EN s2"), "{}", main.body);

    // The /en/ folder: the English site, its template, the menu/s2/top.toml menu.
    let en = get(&state, "/en/").await;
    assert_eq!(en.status, StatusCode::OK, "{}", en.body);
    assert!(en.body.contains("EN s2 /en/ DD.MM.YYYY"), "{}", en.body);
    assert!(en.body.contains("lang=\"en\""), "{}", en.body);
    assert!(
        en.body.contains("Home page") && !en.body.contains("News"),
        "{}",
        en.body
    );

    // A template by the "parameter in URL" condition.
    let print = get(&state, "/en/?print=Y").await;
    assert!(print.body.contains("PRINT s2"), "{}", print.body);

    // Its own domain: the wholesale site with the same content at the root.
    let opt = get_with(&state, "/", &[("host", "opt.example.com:8080")]).await;
    assert_eq!(opt.status, StatusCode::OK, "{}", opt.body);
    assert!(opt.body.contains("OPT s3 /"), "{}", opt.body);

    // The English site's infoblock: #SITE_DIR# is its site's folder.
    let list = get(&state, "/en/news/").await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.body);
    assert!(list.body.contains("EN-LIST /en/news/"), "{}", list.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_site_of_iblock_is_an_error() {
    let site = two_sites().await;
    site.write(
        "schema/news_en.toml",
        "[iblock]\ncode = \"news_en\"\nname = \"News\"\nsites = [\"zz\"]\n",
    );
    let (_, diags) = bystrex_core::Project::load_lenient(site.root());
    assert!(
        diags
            .iter()
            .any(|d| d.is_error() && d.to_string().contains("site \"zz\"")),
        "{diags:?}"
    );
}
