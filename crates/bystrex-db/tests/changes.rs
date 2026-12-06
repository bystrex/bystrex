#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The data version grows on content writes and not on journal writes.

use bystrex_db::Db;

async fn run(db: &Db, sql: &'static str) {
    sqlx::query(sql).execute(db.write()).await.unwrap();
}

#[tokio::test]
async fn content_writes_raise_the_version_and_journal_writes_do_not() {
    let db = Db::memory().await.unwrap();
    let changes = db.changes();

    let start = changes.epoch();
    run(
        &db,
        "INSERT INTO event_log (module, action) VALUES ('m', 'a')",
    )
    .await;
    run(
        &db,
        "INSERT INTO event_queue (name, payload) VALUES ('after:x', '{}')",
    )
    .await;
    assert_eq!(changes.epoch(), start, "journal and queue writes");

    run(
        &db,
        "INSERT INTO iblocks (code, name) VALUES ('news', 'News')",
    )
    .await;
    let after_insert = changes.epoch();
    assert!(after_insert > start);
    assert!(changes.changed_at_ms() > 0);

    // A whole-table delete is not reported row by row; it still counts.
    run(&db, "DELETE FROM redirects").await;
    assert!(changes.epoch() > after_insert);

    // A rolled back write leaves no pending mark behind.
    let mut tx = db.write().begin().await.unwrap();
    sqlx::query("INSERT INTO iblocks (code, name) VALUES ('x', 'X')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let after_rollback = changes.epoch();
    run(
        &db,
        "INSERT INTO event_log (module, action) VALUES ('m', 'b')",
    )
    .await;
    assert_eq!(changes.epoch(), after_rollback);
}
