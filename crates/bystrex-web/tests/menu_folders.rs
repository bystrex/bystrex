#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Folder menus (`[[folder]]` in `menu/<type>.toml`, like `.<type>.menu.php` in
//! Bitrix folders): a page gets the menu of the nearest folder up the address,
//! `CHILD_MENU_TYPE` takes subitems from the menu of exactly the item's folder, an item
//! is selected by additional links too, an item with a condition that cannot be migrated
//! is hidden. Attack: the name, parameters and additional links from the menu file
//! come out only escaped.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};
use serde_json::Value;

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const TOP: &str = r#"
[[item]]
title = "Home"
url = "/"

[[item]]
title = "About the company <b>"
url = "/about/"
additional = ["/company/", "/x/\"><img src=x>"]
params = { icon = "<script>alert(1)</script>" }

[[item]]
title = "Account"
url = "/personal/"
condition = "$USER->IsAuthorized()"
"#;

const LEFT: &str = r#"
[[item]]
title = "Left at the root"
url = "/news/"

[[folder]]
path = "/about/"

[[folder.item]]
title = "Overview"
url = "/about/"

[[folder.item]]
title = "History"
url = "/about/history/"

[[folder.item]]
title = "Hidden"
url = "/about/secret/"
condition = "CSite::InGroup([1])"
"#;

fn page(site: &TestSite, rel: &str) {
    put(
        site,
        rel,
        "---\ntitle: Page\n---\n\
         <pre id=\"top\">{{ block(\"bx:menu\", template=\"dump\", ROOT_MENU_TYPE=\"top\", \
         CHILD_MENU_TYPE=\"left\", MAX_LEVEL=3) }}</pre>\
         <pre id=\"left\">{{ block(\"bx:menu\", template=\"dump\", ROOT_MENU_TYPE=\"left\") }}</pre>",
    );
}

fn dumped(body: &str, id: &str) -> Vec<Value> {
    let start = format!("<pre id=\"{id}\">");
    let tail = body
        .split(&start)
        .nth(1)
        .unwrap_or_else(|| panic!("{body}"));
    let json = tail.split("</pre>").next().unwrap();
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}"))
}

fn texts(rows: &[Value]) -> Vec<String> {
    rows.iter()
        .map(|r| format!("{}:{}", r["DEPTH_LEVEL"], r["TEXT"].as_str().unwrap()))
        .collect()
}

fn selected(rows: &[Value]) -> Vec<&str> {
    rows.iter()
        .filter(|r| r["SELECTED"] == true)
        .map(|r| r["LINK"].as_str().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn folder_menus_follow_the_page() {
    let site = TestSite::new().await;
    put(&site, "menu/top.toml", TOP);
    put(&site, "menu/left.toml", LEFT);
    put(
        &site,
        "local/templates/main/components/bx/menu/dump/template.html",
        "{{ arResult|tojson }}",
    );
    page(&site, "pages/about/history/index.html");
    page(&site, "pages/company.html");
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/about/history/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let top = dumped(&reply.body, "top");
    // Subitems come from the left menu of exactly the item's folder (the root for "Home");
    // "Overview" with the parent's link is not expanded again; "Account" and
    // "Hidden" with a condition are not output.
    assert_eq!(
        texts(&top),
        [
            "1:Home",
            "2:Left at the root",
            "1:About the company &lt;b&gt;",
            "2:Overview",
            "2:History"
        ]
    );
    assert_eq!(top[2]["IS_PARENT"], true);
    assert_eq!(top[3]["IS_PARENT"], false);
    // One item is selected, the longest matching one, as in Bitrix.
    assert_eq!(selected(&top), ["/about/history/"]);
    let left = dumped(&reply.body, "left");
    assert_eq!(texts(&left), ["1:Overview", "1:History"]);
    assert_eq!(selected(&left), ["/about/history/"]);

    // A page outside /about/: the root left menu; "About the company" is selected by
    // an additional link.
    let reply = get(&state, "/company/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let top = dumped(&reply.body, "top");
    assert_eq!(selected(&top), ["/about/"]);
    assert_eq!(texts(&dumped(&reply.body, "left")), ["1:Left at the root"]);

    // Attack: values from the menu file are escaped.
    let about = &top[2];
    assert_eq!(
        about["PARAMS"]["icon"],
        "&lt;script&gt;alert(1)&lt;/script&gt;"
    );
    assert_eq!(
        about["ADDITIONAL_LINKS"][1],
        "/x/&quot;&gt;&lt;img src=x&gt;"
    );
    assert!(!reply.body.contains("<script>alert(1)"), "{}", reply.body);
    assert!(!reply.body.contains("<img src=x"), "{}", reply.body);
}
