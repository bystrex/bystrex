#![allow(clippy::unwrap_used, clippy::expect_used)]
//! 1C exchange over HTTP: the `checkauth → init → file → import → complete` session,
//! a repeated export without duplicates, deactivation, login and permissions.

mod common;
mod onec;

use common::PASSWORD;
use onec::*;

#[tokio::test]
async fn full_session_imports_catalog_and_repeats_without_duplicates() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    let answer = exchange.send("GET", "mode=init", Vec::new()).await;
    assert_eq!(
        answer.headers["content-type"],
        "text/html; charset=windows-1251"
    );
    assert_eq!(answer.headers["pragma"], "no-cache");
    exchange.full(&import_xml()).await;

    let in_catalog = format!(
        "SELECT COUNT(*) FROM elements WHERE iblock_id = (SELECT id FROM iblocks WHERE code = '{CATALOG}')"
    );
    assert!(count(&site, &in_catalog).await >= 2);
    assert_eq!(active(&site, "t-drill-100").await, 1);
    assert!(count(&site, "SELECT COUNT(*) FROM catalog_prices").await > 0);
    assert!(
        count(
            &site,
            "SELECT COUNT(*) FROM catalog_products WHERE parent_id IS NOT NULL"
        )
        .await
            > 0
    );
    // Products from the exchange are visible in catalog lists right away, without `bystrex reindex`.
    assert!(listed(&site, "t-saw-1").await);
    // Exchange files are in data/, not in served folders.
    assert!(site.root().join("data/1c_catalog/import.xml").is_file());

    let before = counts(&site).await;
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let again = Exchange::connect(&site, "1c").await;
    again.full(&import_xml()).await;
    assert_eq!(counts(&site).await, before, "{TABLES:?}");
    // A repeated export updates the mark of unchanged products and groups too:
    // `mode=deactivate` with the session start does not turn them off.
    let reply = again
        .get(&format!("mode=deactivate&timestamp={started}"))
        .await;
    assert_eq!(reply, "success\nElement deactivation completed.");
    assert_eq!(active(&site, "t-drill-100").await, 1);
    assert_eq!(section_active(&site, "g-drills").await, 1);
}

#[tokio::test]
async fn missing_goods_are_deactivated() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.full(&import_xml()).await;
    assert_eq!(active(&site, "t-saw-1").await, 1);
    assert!(listed(&site, "t-saw-1").await);

    // A truncated file is refused, rather than deactivating everything not found in it yet.
    let xml = import_xml();
    let cut = String::from_utf8_lossy(&xml)
        .find("<Ид>t-saw-1</Ид>")
        .unwrap();
    assert_eq!(
        exchange.get("mode=init").await,
        "zip=yes\nfile_limit=1048576"
    );
    assert_eq!(exchange.file("import.xml", &xml[..cut]).await, "success\n");
    let text = exchange.import("import.xml").await;
    assert!(text.starts_with("failure\nMetadata import error"), "{text}");
    assert_eq!(active(&site, "t-saw-1").await, 1);
    assert_eq!(active(&site, "t-drill-100").await, 1);

    // A full export without the jigsaw: it becomes inactive, the rest does not.
    let text = String::from_utf8(import_xml()).unwrap();
    let id = text.find("<Ид>t-saw-1</Ид>").unwrap();
    let start = text[..id].rfind("<Товар>").unwrap();
    let end = id + text[id..].find("</Товар>").unwrap() + "</Товар>".len();
    let without = format!("{}{}", &text[..start], &text[end..]);
    assert_eq!(
        exchange.get("mode=init").await,
        "zip=yes\nfile_limit=1048576"
    );
    assert_eq!(
        exchange.file("import.xml", without.as_bytes()).await,
        "success\n"
    );
    assert_eq!(
        exchange.import("import.xml").await,
        "success\nImport completed successfully."
    );
    assert_eq!(active(&site, "t-saw-1").await, 0);
    assert_eq!(active(&site, "t-drill-100").await, 1);
    assert!(
        !listed(&site, "t-saw-1").await,
        "the deactivated product left the lists"
    );

    // mode=deactivate turns off everything not updated since the given time:
    // products and groups from 1C, but not sections created on the site.
    sqlx::query(
        "INSERT INTO sections (iblock_id, code, name)
         SELECT id, 'site_made', 'Site section' FROM iblocks WHERE code = ?1",
    )
    .bind(CATALOG)
    .execute(site.db.write())
    .await
    .unwrap();
    assert_eq!(section_active(&site, "g-tools").await, 1);
    assert_eq!(
        exchange.get("mode=deactivate").await,
        "failure\nElement deactivation failed."
    );
    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let reply = exchange
        .get(&format!("mode=deactivate&timestamp={later}"))
        .await;
    assert_eq!(reply, "success\nElement deactivation completed.");
    assert_eq!(active(&site, "t-drill-100").await, 0);
    assert_eq!(section_active(&site, "g-tools").await, 0);
    let site_made: i64 = sqlx::query_scalar("SELECT active FROM sections WHERE code = 'site_made'")
        .fetch_one(site.db.read())
        .await
        .unwrap();
    assert_eq!(site_made, 1, "the site section is untouched");
}

#[tokio::test]
async fn session_requires_password_cookie_sessid_and_rights() {
    let site = site().await;
    let bad_auth = "failure\nAuthorization failed. Wrong user name or password.";
    assert_eq!(checkauth(&site, "1c", "wrong one").await.text, bad_auth);
    assert_eq!(checkauth(&site, "nobody", PASSWORD).await.text, bad_auth);
    let none = call(
        &site,
        "GET",
        &format!("{URL}&mode=checkauth"),
        &[],
        Vec::new(),
    )
    .await;
    assert_eq!(none.text, bad_auth);

    let exchange = Exchange::connect(&site, "1c").await;
    // Without the session cookie or with a foreign cookie.
    let init = format!("{URL}&mode=init&sessid={}", exchange.sessid);
    assert_eq!(
        call(&site, "GET", &init, &[], Vec::new()).await.text,
        bad_auth
    );
    let forged = vec![("cookie", format!("BYSTREX_1C={}", "0".repeat(64)))];
    assert_eq!(
        call(&site, "GET", &init, &forged, Vec::new()).await.text,
        bad_auth
    );

    // Without sessid or with a wrong one: the request could come from a foreign page.
    let cookie = vec![("cookie", exchange.cookie.clone())];
    for uri in [
        format!("{URL}&mode=init"),
        format!("{URL}&mode=init&sessid=0123"),
    ] {
        let text = call(&site, "GET", &uri, &cookie, Vec::new()).await.text;
        assert!(
            text.starts_with("failure\nRequest source check failed."),
            "{text}"
        );
    }
    let header = vec![
        ("cookie", exchange.cookie.clone()),
        ("x-bitrix-csrf-token", exchange.sessid.clone()),
    ];
    let text = call(
        &site,
        "GET",
        &format!("{URL}&mode=init"),
        &header,
        Vec::new(),
    )
    .await
    .text;
    assert_eq!(text, "zip=yes\nfile_limit=1048576");

    // A user without catalog permission logs in but can do nothing.
    site.user("viewer", &[]).await;
    let viewer = Exchange::connect(&site, "viewer").await;
    let text = viewer.get("mode=init").await;
    assert!(
        text.starts_with("failure\nYou have no permission"),
        "{text}"
    );
}

#[tokio::test]
async fn password_guessing_is_locked() {
    let site = site().await;
    for _ in 0..10 {
        assert!(checkauth(&site, "1c", "guess")
            .await
            .text
            .starts_with("failure"));
    }
    // A correct password after a series of failures is also rejected until the window ends.
    assert!(checkauth(&site, "1c", PASSWORD)
        .await
        .text
        .starts_with("failure"));
}

#[tokio::test]
async fn events_can_refuse_file_and_see_completion() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let site = site().await;
    let bus = site.state.bus();
    bus.on("before:1c.import", |mut ctx| async move {
        if ctx.data["file"] == "offers.xml" {
            ctx.cancel("Prices are closed during stocktaking.");
        }
        Ok(ctx)
    })
    .unwrap();
    let completed = Arc::new(AtomicBool::new(false));
    let flag = completed.clone();
    bus.on("after:1c.complete", move |ctx| {
        let flag = flag.clone();
        async move {
            flag.store(true, Ordering::SeqCst);
            Ok(ctx)
        }
    })
    .unwrap();

    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    exchange.file("import.xml", &import_xml()).await;
    assert_eq!(
        exchange.import("import.xml").await,
        "success\nImport completed successfully."
    );
    let offers = std::fs::read(common::repo().join("fixtures/1c/cml2/offers.xml")).unwrap();
    exchange.file("offers.xml", &offers).await;
    let text = exchange.import("offers.xml").await;
    assert_eq!(text, "failure\nPrices are closed during stocktaking.");
    assert_eq!(count(&site, "SELECT COUNT(*) FROM catalog_prices").await, 0);

    assert_eq!(
        exchange.get("mode=complete").await,
        "success\nFinishing the import"
    );
    site.state.run_queue().await;
    assert!(completed.load(Ordering::SeqCst));
}
