#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The 1C exchange session log: "Store → Settings → 1C exchange
//! log". A session is visible whole, there are no session keys in the log,
//! text from the request is escaped, without catalog permission the page is closed.

mod common;
mod onec;

use axum::http::StatusCode;
use common::PASSWORD;
use onec::*;

const LOG: &str = "/bitrix/admin/exchange_1c_log.php?lang=ru";

async fn journal_text(site: &common::TestSite) -> String {
    let rows: Vec<(Option<String>, String, String, String)> =
        sqlx::query_as("SELECT session, mode, filename, message FROM exchange_1c_log ORDER BY id")
            .fetch_all(site.db.read())
            .await
            .unwrap();
    format!("{rows:?}")
}

#[tokio::test]
async fn session_is_journaled_and_shown() {
    let site = site().await;
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.full(&import_xml()).await;

    let mut admin = site.login("1c").await;
    let desktop = admin.get("/bitrix/admin/").await;
    assert!(desktop.body.contains("1C exchange log"), "menu item");
    let list = admin.get(LOG).await;
    assert_eq!(list.status, StatusCode::OK);
    assert!(list.body.contains("1C exchange log"));
    assert!(list.body.contains(">1c<"), "session user");
    assert!(list.body.contains("complete: Finishing the import"));

    let session: String =
        sqlx::query_scalar("SELECT session FROM exchange_1c_log WHERE session IS NOT NULL LIMIT 1")
            .fetch_one(site.db.read())
            .await
            .unwrap();
    let steps = admin.get(&format!("{LOG}&session={session}")).await;
    assert_eq!(steps.status, StatusCode::OK);
    for text in [
        "checkauth",
        "init",
        "import.xml",
        "offers.xml",
        "Import completed successfully.",
    ] {
        assert!(steps.body.contains(text), "no {text}");
    }
    // Two parts of import.xml are two `file` rows, not one.
    let files: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM exchange_1c_log WHERE mode = 'file' AND filename = 'import.xml'",
    )
    .fetch_one(site.db.read())
    .await
    .unwrap();
    assert_eq!(files, 2);
}

/// Attack: people with catalog permission read the log, so it must contain
/// no password, token or `sessid` that could be used to log in to the exchange.
#[tokio::test]
async fn journal_keeps_no_secrets() {
    let site = site().await;
    let wrong = checkauth(&site, "1c", "someone-elses-password-987").await;
    assert!(wrong.text.starts_with("failure"));
    let exchange = Exchange::connect(&site, "1c").await;
    exchange.get("mode=init").await;
    let token = exchange.cookie.trim_start_matches("BYSTREX_1C=").to_owned();

    let text = journal_text(&site).await;
    assert!(text.contains("checkauth"), "{text}");
    for secret in [
        PASSWORD,
        "someone-elses-password-987",
        &token,
        &exchange.sessid,
    ] {
        assert!(
            !text.contains(secret),
            "the log contains {secret:?}: {text}"
        );
    }
    // A failed login is a record without a session.
    let anonymous: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM exchange_1c_log WHERE session IS NULL AND status = 'failure'",
    )
    .fetch_one(site.db.read())
    .await
    .unwrap();
    assert_eq!(anonymous, 1);
}

/// Attack: the file name comes from the client and gets into the log; on the page
/// it is escaped.
#[tokio::test]
async fn hostile_filename_is_escaped() {
    let site = site().await;
    site.filter_off().await;
    let exchange = Exchange::connect(&site, "1c").await;
    let answer = exchange
        .get("mode=import&filename=%3Cscript%3Ealert(1)%3C/script%3E.xml")
        .await;
    assert!(answer.starts_with("failure"), "{answer}");

    let mut admin = site.login("1c").await;
    let session: String =
        sqlx::query_scalar("SELECT session FROM exchange_1c_log WHERE session IS NOT NULL LIMIT 1")
            .fetch_one(site.db.read())
            .await
            .unwrap();
    let steps = admin.get(&format!("{LOG}&session={session}")).await;
    assert_eq!(steps.status, StatusCode::OK);
    assert!(
        !steps.body.contains("<script>alert(1)"),
        "the file name is not escaped"
    );
    assert!(steps.body.contains("&lt;script&gt;alert(1)"));
}

#[tokio::test]
async fn journal_needs_catalog_right() {
    let site = site().await;
    site.user("nobody", &[]).await;
    let mut nobody = site.login_any("nobody").await;
    assert_eq!(nobody.get(LOG).await.status, StatusCode::FORBIDDEN);
}
