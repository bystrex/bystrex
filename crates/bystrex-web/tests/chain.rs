#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Navigation chain items from a page, `$APPLICATION->AddChainItem`:
//! the chain sees items added even
//! below its output; foreign titles and links do not escape the markup.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Chain items from the "Breadcrumbs" block on the page.
fn nav(body: &str) -> Vec<&str> {
    body.split("aria-label=\"Breadcrumbs\">")
        .skip(1)
        .map(|n| n.split("</nav>").next().unwrap_or_default())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn chain_items_from_page_and_later() {
    let site = TestSite::new().await;
    put(&site, "pages/shop/_section.toml", "name = \"Shop\"\n");
    put(
        &site,
        "pages/shop/item.html",
        "---\ntitle: Product\n---\n<p>body</p>{{ bx_chain_add(\"Kettle\", \"/shop/item/\") }}",
    );
    // The chain was output before the item was added: a second pass.
    put(
        &site,
        "pages/shop/late.html",
        "---\ntitle: Late\n---\n{{ block(\"bx:breadcrumbs\") }}\
         {{ bx_view_add(\"side\", \"<i>aside</i>\"|safe) }}<aside>{{ bx_view_show(\"side\") }}</aside>\
         <p>after</p>{{ bx_chain_add(\"Late &quot;item&quot;\") }}",
    );
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/shop/item/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let chains = nav(&reply.body);
    assert_eq!(chains.len(), 1, "{}", reply.body);
    let chain = chains[0];
    let shop = chain.find("href=\"/shop/\">Shop</a>").expect("section");
    let item = chain.find("href=\"/shop/item/\">Kettle</a>").expect("item");
    assert!(shop < item, "{chain}");
    // The page's own title is replaced by the added item.
    assert!(!chain.contains("Product"), "{chain}");

    let reply = get(&state, "/shop/late/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let chains = nav(&reply.body);
    assert_eq!(chains.len(), 2, "{}", reply.body);
    for chain in chains {
        assert!(chain.contains("Late &quot;item&quot;"), "{chain}");
    }
    // The second pass does not double the deferred output and the body.
    assert_eq!(
        reply.body.matches("<i>aside</i>").count(),
        1,
        "{}",
        reply.body
    );
    assert_eq!(
        reply.body.matches("<p>after</p>").count(),
        1,
        "{}",
        reply.body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_chain_items_are_contained() {
    let site = TestSite::new().await;
    put(
        &site,
        "pages/evil.html",
        "---\ntitle: Evil\n---\n\
         {{ bx_chain_add(\"&lt;script&gt;alert(1)&lt;/script&gt;\", \"javascript:alert(2)\") }}\
         {{ bx_chain_add(\"Foreign\", \"//evil.test/\") }}\
         {{ bx_chain_add(\"Slash\", \"/\\\\evil.test\") }}",
    );
    let mut many = String::from("---\ntitle: Many\n---\n");
    for i in 0..101 {
        many.push_str(&format!("{{{{ bx_chain_add(\"i{i}\") }}}}"));
    }
    put(&site, "pages/many.html", &many);
    let state = site.state(Mode::Dev).await;

    let reply = get(&state, "/evil/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    assert!(!body.contains("<script>alert(1)"), "{body}");
    assert!(body.contains("&lt;script&gt;alert(1)"), "{body}");
    for bad in ["javascript:", "//evil.test", "\\evil.test"] {
        assert!(!body.contains(&format!("href=\"{bad}")), "{bad}\n{body}");
    }
    assert!(body.contains("<span>Foreign</span>"), "{body}");

    // Extra items are a template error of this page; the server keeps working.
    let reply = get(&state, "/many/").await;
    assert!(reply.status.is_server_error(), "{}", reply.status);
    assert_eq!(get(&state, "/evil/").await.status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn breadcrumbs_carry_json_ld_that_a_title_cannot_break() {
    let site = TestSite::new().await;
    put(&site, "pages/shop/_section.toml", "name = \"Shop\"\n");
    put(
        &site,
        "pages/shop/evil.html",
        "---\ntitle: Evil\n---\n{{ block(\"bx:breadcrumbs\") }}\
         {{ bx_chain_add(\"</script><script>alert(1)</script>\", \"javascript:alert(1)\") }}\
         {{ ld_json({\"name\": \"<!-- x\"}) }}",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/shop/evil/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    let ld = body
        .split("<script type=\"application/ld+json\">")
        .nth(1)
        .and_then(|s| s.split("</script>").next())
        .expect("a JSON-LD block");
    let v: serde_json::Value = serde_json::from_str(ld).unwrap();
    assert_eq!(v["@type"], "BreadcrumbList");
    let list = v["itemListElement"].as_array().unwrap();
    let shop = list.iter().find(|i| i["name"] == "Shop").expect("section");
    assert!(shop["item"].as_str().unwrap().ends_with("/shop/"), "{v}");
    // A script link is not an address of the list; the title stays text.
    let last = list.last().unwrap();
    assert!(last["name"].as_str().unwrap().contains("alert"), "{v}");
    assert!(last.get("item").is_none(), "{v}");
    assert!(!body.contains("<script>alert(1)"), "{body}");
    assert!(!body.contains("\"<!-- x"), "{body}");
}
