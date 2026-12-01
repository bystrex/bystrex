#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `arResult` of the `bx:menu` and `bx:breadcrumbs` blocks against the
//! `fixtures/compat/template-data.json` cases (`menu`, `breadcrumb`):
//! a migrated menu or chain template gets the same keys and values.
//! There is one deliberate difference: strings are escaped (a security rule),
//! and the migrated template outputs them without escaping again.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, repo, TestSite};
use serde_json::{Map, Value};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn fixture(component: &str) -> Value {
    let path = repo().join("fixtures/compat/template-data.json");
    let all: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    all["components"][component].clone()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// A case with escaped strings in `keys` (and in string lists).
fn escaped(mut want: Value, keys: &[&str]) -> Value {
    for row in want.as_array_mut().unwrap() {
        for key in keys {
            match row.get_mut(*key) {
                Some(Value::String(s)) => *s = escape(s),
                Some(Value::Array(list)) => {
                    for v in list {
                        if let Value::String(s) = v {
                            *s = escape(s);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    want
}

/// Jinja values for call parameters: `KEY=value, …`.
fn kwargs(params: &Map<String, Value>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn dumped(body: &str, id: &str) -> Value {
    let start = format!("<pre id=\"{id}\">");
    let tail = body
        .split(&start)
        .nth(1)
        .unwrap_or_else(|| panic!("{id}\n{body}"));
    let json = tail.split("</pre>").next().unwrap();
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}"))
}

/// A case item whose `ITEM_TYPE` and the rest are derived from the link:
/// a Bystrex menu file stores only the name, link and nested items.
fn menu_toml(rows: &[Value]) -> String {
    let mut out = String::new();
    for row in rows {
        let text = row["TEXT"].as_str().unwrap();
        let link = row["LINK"].as_str().unwrap();
        if row["DEPTH_LEVEL"] == 1 {
            out.push_str(&format!("\n[[item]]\ntitle = {text:?}\nurl = {link:?}\n"));
        } else {
            out.push_str(&format!(
                "[[item.children]]\ntitle = {text:?}\nurl = {link:?}\n"
            ));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn menu_and_chain_match_reference() {
    // The reference was taken from a Russian site, so the section names stay Russian.
    let menu = fixture("menu");
    let chain = fixture("breadcrumb");
    let current = menu["current_page"].as_str().unwrap();
    assert_eq!(current, "/catalog/napitki/chai/");

    let site = TestSite::new().await;
    put(
        &site,
        "menu/top.toml",
        &menu_toml(menu["result"].as_array().unwrap()),
    );
    put(&site, "pages/_section.toml", "name = \"Главная\"\n");
    put(&site, "pages/catalog/_section.toml", "name = \"Каталог\"\n");
    put(
        &site,
        "pages/catalog/napitki/_section.toml",
        "name = \"Напитки\"\n",
    );
    put(
        &site,
        "pages/catalog/napitki/chai/_section.toml",
        "name = \"Чай\"\n",
    );
    let dump = |id: &str| format!("<pre id=\"{id}\">{{{{ arResult|tojson }}}}</pre>");
    put(
        &site,
        "local/templates/main/components/bx/menu/dump/template.html",
        &dump("menu"),
    );
    put(
        &site,
        "local/templates/main/components/bx/breadcrumbs/dump/template.html",
        &dump("chain"),
    );
    // The component writes `MENU_DIR` into `arParams` itself: the call does not pass it.
    let mut params = menu["params"].as_object().unwrap().clone();
    params.remove("MENU_DIR");
    put(
        &site,
        "pages/catalog/napitki/chai/index.html",
        &format!(
            "---\ntitle: Чай\n---\n{{{{ block(\"bx:menu\", template=\"dump\", {}) }}}}\
             {{{{ block(\"bx:breadcrumbs\", template=\"dump\") }}}}",
            kwargs(&params)
        ),
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, current).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    let want = escaped(menu["result"].clone(), &["TEXT", "LINK", "CHAIN"]);
    assert_eq!(dumped(&reply.body, "menu"), want);
    let want = escaped(chain["result"].clone(), &["TITLE", "LINK"]);
    assert_eq!(dumped(&reply.body, "chain"), want);
}

/// Attack: markup and `javascript:` from a menu file do not escape into the markup
/// of a migrated template that outputs values as in Bitrix (`|safe`).
#[tokio::test(flavor = "multi_thread")]
async fn hostile_menu_items_stay_text() {
    let site = TestSite::new().await;
    put(&site,
        "menu/top.toml",
        "[[item]]\ntitle = \"<script>alert(1)</script>\"\nurl = \"/x/\\\"><img src=x onerror=alert(2)>\"\n\
         [[item]]\ntitle = \"Link\"\nurl = \"javascript:alert(3)\"\n",
    );
    put(&site,
        "local/templates/main/components/bx/menu/raw/template.html",
        "{% for arItem in arResult %}<a href=\"{{ arItem.LINK|safe }}\" data-p=\"{{ arItem.PERMISSION }}\" \
         data-s=\"{% if arItem.SELECTED %}Y{% endif %}\">{{ arItem.TEXT|safe }}</a>{% endfor %}",
    );
    put(&site,
        "pages/evil.html",
        "---\ntitle: Evil\n---\n{{ block(\"bx:menu\", template=\"raw\", ROOT_MENU_TYPE=\"top\", ALLOW_MULTI_SELECT=\"Y\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/evil/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(!body.contains("<script>alert(1)"), "{body}");
    assert!(!body.contains("<img src=x"), "{body}");
    assert!(body.contains("&lt;script&gt;alert(1)"), "{body}");
    // A scheme link is not selected and is marked as external.
    assert!(body.contains("data-p=\"Z\" data-s=\"\">Link"), "{body}");
}
