#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The YML feed at the configured address: shop, categories and offers with
//! prices from `fixtures/catalog.json`; a catalog larger than one page is
//! complete; text from the catalog cannot break the XML or add foreign links.

mod common;
mod shop;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use shop::{send, shop};

const FEED: &str = "/bitrix/catalog_export/yandex.php";

#[tokio::test(flavor = "multi_thread")]
async fn feed_lists_priced_offers() {
    let (site, state, drill, _) = shop().await;
    let toml = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
    site.write(
        "bystrex.toml",
        &format!("{toml}\n[feed]\nyml = \"{FEED}\"\ncompany = \"Test & Co\"\n"),
    );
    state.reload().await.unwrap();
    sqlx::query("UPDATE elements SET name = 'Drill </name><script>x</script>\u{1}', url = 'javascript:alert(1)' WHERE id = ?1")
        .bind(drill)
        .execute(site.db.write())
        .await
        .unwrap();
    // 600 more priced products: more than one page of the feed.
    let (iblock, price_type): (i64, i64) = sqlx::query_as(
        "SELECT e.iblock_id, p.price_type_id FROM elements e JOIN catalog_prices p ON p.element_id = e.id WHERE e.id = ?1",
    )
    .bind(drill)
    .fetch_one(site.db.read())
    .await
    .unwrap();
    for n in 0..600 {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO elements (iblock_id, code, name, url) VALUES (?1, ?2, ?3, ?4) RETURNING id",
        )
        .bind(iblock)
        .bind(format!("bulk-{n}"))
        .bind(format!("Bulk {n}"))
        .bind(format!("/catalog/bulk-{n}/"))
        .fetch_one(site.db.write())
        .await
        .unwrap();
        sqlx::query("INSERT INTO catalog_prices (element_id, price_type_id, amount, currency) VALUES (?1, ?2, 10000, 'RUB')")
            .bind(id)
            .bind(price_type)
            .execute(site.db.write())
            .await
            .unwrap();
    }

    let r = send(&state, Request::get(FEED).body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::OK);
    let xml = r.body;
    assert!(
        xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"),
        "{xml}"
    );
    assert!(
        xml.trim_end().ends_with("</yml_catalog>"),
        "{}",
        &xml[xml.len() - 200..]
    );
    assert!(xml.contains("<company>Test &amp; Co</company>"));
    assert!(xml.contains("<currency id=\"RUB\" rate=\"1\"/>"));
    assert!(xml.contains("<category id="), "categories");
    assert!(xml.contains("<price>4990.00</price>"), "drill price");
    assert_eq!(xml.matches("<name>Bulk ").count(), 600);
    assert!(xml.contains("<url>http://localhost:8080/catalog/bulk-599/</url>"));
    // Catalog text stays text; a script link is not an offer address.
    assert!(
        xml.contains("Drill &lt;/name&gt;&lt;script&gt;x&lt;/script&gt;</name>"),
        "escaped"
    );
    assert!(!xml.contains("javascript:") && !xml.contains('\u{1}'));
    assert_eq!(
        xml.matches("<offer ").count(),
        xml.matches("</offer>").count()
    );

    // Other addresses and methods are the site as usual.
    let other = send(
        &state,
        Request::get("/bitrix/catalog_export/other.php")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_feed_without_its_address() {
    let (_site, state, _, _) = shop().await;
    let r = send(&state, Request::get(FEED).body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}
