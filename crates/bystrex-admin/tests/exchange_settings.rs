#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `[exchange_1c]` in `bystrex.toml`: what to do with missing products
//! and groups, the file part size, archives.

mod common;
mod onec;

use common::TestSite;
use onec::*;

async fn configure(site: &TestSite, section: &str) {
    let path = site.root().join("bystrex.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = match text.find("\n[exchange_1c]") {
        Some(at) => text[..at].to_owned(),
        None => text,
    };
    std::fs::write(&path, format!("{text}\n[exchange_1c]\n{section}")).unwrap();
    site.state.reload().await.unwrap();
    let settings = site.state.site().await.project.config.exchange_1c.clone();
    assert_ne!(
        settings,
        bystrex_core::exchange_1c::ExchangeConfig::default(),
        "settings read"
    );
}

/// A full export without the jigsaw.
fn without_saw() -> Vec<u8> {
    let text = String::from_utf8(import_xml()).unwrap();
    let id = text.find("<Ид>t-saw-1</Ид>").unwrap();
    let start = text[..id].rfind("<Товар>").unwrap();
    let end = id + text[id..].find("</Товар>").unwrap() + "</Товар>".len();
    format!("{}{}", &text[..start], &text[end..]).into_bytes()
}

async fn import_full(exchange: &Exchange<'_>, xml: &[u8]) {
    assert!(exchange.get("mode=init").await.starts_with("zip="));
    assert_eq!(exchange.file("import.xml", xml).await, "success\n");
    assert_eq!(
        exchange.import("import.xml").await,
        "success\nImport completed successfully."
    );
}

#[tokio::test]
async fn missing_goods_and_groups_follow_settings() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.full(&import_xml()).await;
    // A group that once came from 1C but is missing from the new export.
    sqlx::query(
        "INSERT INTO sections (iblock_id, xml_id, code, name)
         SELECT id, 'gone-group', 'gone', 'Removed group' FROM iblocks WHERE code = ?1",
    )
    .bind(CATALOG)
    .execute(site.db.write())
    .await
    .unwrap();

    configure(
        &site,
        "missing_elements = \"none\"\nmissing_sections = \"none\"\n",
    )
    .await;
    import_full(&exchange, &without_saw()).await;
    assert_eq!(active(&site, "t-saw-1").await, 1, "the product stayed");
    assert_eq!(
        section_active(&site, "gone-group").await,
        1,
        "the group stayed"
    );
    // mode=deactivate turns nothing off either, but 1C gets success.
    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let reply = exchange
        .get(&format!("mode=deactivate&timestamp={later}"))
        .await;
    assert_eq!(reply, "success\nElement deactivation completed.");
    assert_eq!(active(&site, "t-drill-100").await, 1);
    assert_eq!(section_active(&site, "gone-group").await, 1);

    // Groups are turned off, products are not.
    configure(&site, "missing_elements = \"none\"\n").await;
    import_full(&exchange, &without_saw()).await;
    assert_eq!(section_active(&site, "gone-group").await, 0);
    assert_eq!(active(&site, "t-saw-1").await, 1);
}

#[tokio::test]
async fn part_size_and_archives_follow_settings() {
    let site = site().await;
    configure(&site, "file_limit = 65536\nzip = false\n").await;
    let exchange = Exchange::connect(&site, "1c").await;
    assert_eq!(exchange.get("mode=init").await, "zip=no\nfile_limit=65536");

    let big = vec![b' '; 65_537];
    assert!(exchange
        .file("big.xml", &big)
        .await
        .starts_with("failure\n"));
    assert!(!site.root().join("data/1c_catalog/big.xml").exists());

    // Archives are disabled: the unpacker is unavailable, the archive is not written.
    let archive = zip(&[("import.xml", b"<x/>".as_slice())]);
    assert_eq!(
        exchange.file("import.zip", &archive).await,
        "failure\nUnknown command."
    );
    assert!(!site.root().join("data/1c_catalog/import.zip").exists());

    assert_eq!(exchange.file("small.xml", &[b' '; 100]).await, "success\n");
}
