#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Restoring the database from a backup: server lock, backup check, the previous database
//! is kept, a backup of an older schema catches up with migrations.

use std::path::Path;

use bystrex_db::backup::{self, ServerLock};
use bystrex_db::event_log::{self, Entry};
use bystrex_db::Db;

async fn mark(db: &Db, action: &str) {
    let entry = Entry {
        user_id: None,
        module: "main",
        action,
        object_kind: "test",
        object_id: "1".into(),
        description: String::new(),
    };
    event_log::push(db, &entry).await.unwrap();
}

async fn actions(path: &Path) -> Vec<String> {
    let db = Db::open(path).await.unwrap();
    let mut out: Vec<String> = event_log::recent(&db, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.action)
        .collect();
    db.close().await;
    out.sort();
    out
}

#[tokio::test]
async fn restore_replaces_database_and_keeps_previous() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let db_path = root.join("data/bystrex.db");
    let copy = root.join("copy.db");

    let db = Db::open(&db_path).await.unwrap();
    mark(&db, "before").await;
    backup::snapshot(&db, &copy).await.unwrap();
    mark(&db, "after").await;
    db.close().await;

    // While the server holds the lock, restore refuses and touches nothing.
    let lock = ServerLock::acquire(&db_path).unwrap();
    let busy = backup::restore(root, &db_path, &copy).await.unwrap_err();
    assert!(
        busy.to_string().contains("stop the Bystrex server"),
        "{busy}"
    );
    drop(lock);
    assert_eq!(actions(&db_path).await, ["after", "before"]);

    let restored = backup::restore(root, &db_path, &copy).await.unwrap();
    assert_eq!(actions(&db_path).await, ["before"]);
    let previous = restored.previous.unwrap();
    assert!(previous.name.starts_with("before-restore-"), "{previous:?}");
    let saved = backup::dir(root).join(&previous.name);
    assert_eq!(actions(&saved).await, ["after", "before"]);
    assert!(!root.join("data/bystrex.db.restore").exists());

    // After the restore the server can take the lock again.
    drop(ServerLock::acquire(&db_path).unwrap());
}

#[tokio::test]
async fn restore_rejects_bad_copies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let db_path = root.join("data/bystrex.db");
    let db = Db::open(&db_path).await.unwrap();
    mark(&db, "current").await;
    db.close().await;

    let missing = backup::restore(root, &db_path, &root.join("nope.db"))
        .await
        .unwrap_err();
    assert!(missing.to_string().contains("no"), "{missing}");

    let junk = root.join("junk.db");
    std::fs::write(&junk, b"not a database at all").unwrap();
    assert!(backup::restore(root, &db_path, &junk).await.is_err());

    // Someone else's SQLite database, without the schema version table.
    let foreign = root.join("foreign.db");
    let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=rwc", foreign.display()))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE t (x INTEGER)")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let err = backup::restore(root, &db_path, &foreign).await.unwrap_err();
    assert!(
        err.to_string().contains("not a Bystrex database backup"),
        "{err}"
    );

    // A backup from a newer version is not restored.
    let newer = root.join("newer.db");
    let db = Db::open(&newer).await.unwrap();
    sqlx::query("INSERT INTO schema_migrations (version) VALUES (100000)")
        .execute(db.write())
        .await
        .unwrap();
    db.close().await;
    let err = backup::restore(root, &db_path, &newer).await.unwrap_err();
    assert!(err.to_string().contains("a newer Bystrex version"), "{err}");

    // No failed attempt touched the current database or left backups behind.
    assert_eq!(actions(&db_path).await, ["current"]);
    assert!(backup::list(root).is_empty());
}
