#![allow(clippy::unwrap_used, clippy::expect_used)]
//! 1C exchange: file names, limits, archives, images and a disabled exchange.

mod common;
mod onec;

use axum::http::StatusCode;
use common::{repo, TestSite, PASSWORD};
use onec::*;

#[tokio::test]
async fn file_names_and_sizes_are_checked() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    let unknown = "failure\nUnknown command.";
    for name in [
        "../../index.php",
        "a.php",
        "%2e%2e/x.xml",
        "..%2F..%2Fx.xml",
        "import_files/.htaccess",
        "x.xml%00.jpg",
    ] {
        assert_eq!(
            exchange.file(name, b"<?php echo 1;").await,
            unknown,
            "{name}"
        );
    }
    assert!(!site.root().join("index.php").exists());
    assert!(!site.root().join("data/x.xml").exists());
    // A file is accepted only via POST.
    assert_eq!(exchange.get("mode=file&filename=import.xml").await, unknown);
    assert_eq!(
        exchange.get("mode=import&filename=../config.xml").await,
        unknown
    );
    assert_eq!(
        exchange.get("mode=import&filename=absent.xml").await,
        "failure\nImport file open error."
    );
    assert_eq!(exchange.get("mode=nonsense").await, unknown);

    let big = vec![b'x'; (1 << 20) + 1];
    let text = exchange.file("import.xml", &big).await;
    assert_eq!(text, "failure\nThe exchange folder size limit is exceeded.");

    // Corrupted XML gives a refusal, not a server panic.
    exchange
        .file("broken.xml", b"<?xml version=\"1.0\"?><a><b></a>")
        .await;
    let text = exchange.import("broken.xml").await;
    assert!(text.starts_with("failure"), "{text}");
    let unclosed = "<КоммерческаяИнформация><Каталог><Ид>c</Ид></Товары></КоммерческаяИнформация>";
    exchange.file("unclosed.xml", unclosed.as_bytes()).await;
    let text = exchange.import("unclosed.xml").await;
    assert!(text.starts_with("failure"), "{text}");
}

#[tokio::test]
async fn archives_are_unpacked_safely() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    let offers = std::fs::read(repo().join("fixtures/1c/cml2/offers.xml")).unwrap();
    let good = zip(&[("import.xml", &import_xml()), ("offers.xml", &offers)]);
    assert_eq!(exchange.file("goods.zip", &good).await, "success\n");
    let first = exchange.get("mode=import&filename=import.xml").await;
    assert_eq!(first, "progress\nArchive unpacked.");
    assert_eq!(
        exchange.import("import.xml").await,
        "success\nImport completed successfully."
    );
    assert_eq!(
        exchange.import("offers.xml").await,
        "success\nImport completed successfully."
    );
    assert_eq!(active(&site, "t-drill-100").await, 1);

    // An archive escaping the exchange folder is rejected entirely.
    exchange.get("mode=init").await;
    let evil = zip(&[
        ("import.xml", &import_xml()),
        ("../../local/evil.xml", b"<x/>"),
    ]);
    assert_eq!(exchange.file("evil.zip", &evil).await, "success\n");
    let text = exchange.get("mode=import&filename=import.xml").await;
    assert_eq!(text, "failure\nArchive unpacking failed.");
    assert!(!site.root().join("local/evil.xml").exists());

    // Garbage instead of an archive.
    exchange.get("mode=init").await;
    exchange.file("junk.zip", b"PK\x03\x04 not a zip").await;
    let text = exchange.get("mode=import&filename=import.xml").await;
    assert_eq!(text, "failure\nArchive unpacking failed.");
}

#[tokio::test]
async fn disabled_exchange_is_not_found_and_other_types_are_refused() {
    let off = TestSite::new().await;
    off.user("1c", &[1]).await;
    let answer = checkauth(&off, "1c", PASSWORD).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);

    let site = site().await;
    let auth = vec![("authorization", basic("1c", PASSWORD))];
    let sale = call(
        &site,
        "GET",
        "/bitrix/admin/1c_exchange.php?type=sale&mode=checkauth",
        &auth,
        Vec::new(),
    )
    .await;
    assert_eq!(sale.text, "failure\nUnknown command type.");
}

#[tokio::test]
async fn pictures_go_to_media_library_from_inside_exchange_folder_only() {
    let site = site().await;
    let media = "SELECT COUNT(*) FROM media_items";
    let before = count(&site, media).await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    // The second "image" is a script posing as JPEG: it does not get into the media library.
    let archive = zip(&[
        ("import.xml", &import_xml()),
        ("import_files/aa/aa11.jpg", JPEG),
        ("import_files/aa/aa12.jpg", b"<?php system($_GET[1]);"),
    ]);
    exchange.file("goods.zip", &archive).await;
    exchange.get("mode=import&filename=import.xml").await;
    assert_eq!(
        exchange.import("import.xml").await,
        "success\nImport completed successfully."
    );
    let picture = "SELECT COUNT(*) FROM elements WHERE xml_id = 't-drill-100' AND detail_picture IS NOT NULL \
                   AND preview_picture = detail_picture AND json_extract(props, '$.MORE_PHOTO') = json('[]')";
    assert_eq!(count(&site, picture).await, 1);
    assert_eq!(count(&site, media).await, before + 1);
    assert_eq!(spools(&site), 0, "the temporary file list is deleted");

    // A link from the exchange folder to a site file is not read.
    #[cfg(unix)]
    {
        exchange.get("mode=init").await;
        let secret = site.root().join("secret.jpg");
        std::fs::write(&secret, [JPEG, b"secret"].concat()).unwrap();
        let pics = site.root().join("data/1c_catalog/import_files/aa");
        std::fs::create_dir_all(&pics).unwrap();
        std::os::unix::fs::symlink(&secret, pics.join("aa11.jpg")).unwrap();
        exchange.file("import.xml", &import_xml()).await;
        assert_eq!(
            exchange.import("import.xml").await,
            "success\nImport completed successfully."
        );
        assert_eq!(count(&site, media).await, before + 1);
    }
}

#[tokio::test]
async fn same_price_type_twice_stops_exchange() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.full(&import_xml()).await;
    let prices = count(&site, "SELECT COUNT(*) FROM catalog_prices").await;

    let offers = std::fs::read_to_string(repo().join("fixtures/1c/cml2/offers.xml")).unwrap();
    let twice = offers.replacen("<Ид>pt-opt</Ид>", "<Ид>pt-retail</Ид>", 1);
    assert_ne!(twice, offers);
    exchange.get("mode=init").await;
    assert_eq!(
        exchange.file("offers.xml", twice.as_bytes()).await,
        "success\n"
    );
    assert_eq!(
        exchange.import("offers.xml").await,
        "failure\nThe export has prices with the same name. The exchange cannot continue."
    );
    assert_eq!(
        count(&site, "SELECT COUNT(*) FROM catalog_prices").await,
        prices,
        "prices are untouched"
    );
}
