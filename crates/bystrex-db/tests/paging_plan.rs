#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Paged walking over elements goes by the primary key. The site does not collect
//! statistics (`ANALYZE`), and without a hint SQLite chose the infoblock index
//! and sorted the whole infoblock on every batch: with 800 thousand
//! products, address recomputation after import grew quadratically.

use bystrex_db::{elements, urls, Db};

async fn plan(db: &Db, sql: &str) -> String {
    let rows: Vec<(i64, i64, i64, String)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
            .bind(1i64)
            .bind(0i64)
            .bind(500i64)
            .fetch_all(db.read())
            .await
            .unwrap();
    rows.into_iter().map(|r| r.3).collect::<Vec<_>>().join("; ")
}

#[tokio::test]
async fn element_pages_walk_the_primary_key() {
    let db = Db::memory().await.unwrap();
    for sql in [urls::ELEMENTS_PAGE, elements::ACTIVE_PAGE] {
        let plan = plan(&db, sql).await;
        assert!(plan.contains("INTEGER PRIMARY KEY"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
