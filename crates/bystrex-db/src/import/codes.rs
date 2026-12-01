//! Symbolic codes from the 1C exchange: the record carries a code derived from the name, and the
//! database picks a free code. So a product's address does not depend on the order of products
//! in the export: two "Jigsaws" do not swap addresses on the next exchange.

use sqlx::SqliteConnection;

use crate::error::DbError;

#[derive(Debug, Clone, Copy)]
pub(super) enum Table {
    Elements,
    Sections,
}

impl Table {
    fn taken_sql(self) -> &'static str {
        match self {
            Table::Elements => {
                "SELECT EXISTS (SELECT 1 FROM elements
                 WHERE iblock_id = ?1 AND code = ?2 AND id IS NOT ?3)"
            }
            Table::Sections => {
                "SELECT EXISTS (SELECT 1 FROM sections
                 WHERE iblock_id = ?1 AND code = ?2 AND id IS NOT ?3)"
            }
        }
    }

    /// How many codes of the form `<base>_…` exist: the search starts from this number so
    /// that a thousand identical names are not checked one by one.
    fn suffixed_sql(self) -> &'static str {
        match self {
            Table::Elements => {
                "SELECT COUNT(*) FROM elements
                 WHERE iblock_id = ?1 AND code >= ?2 || '_' AND code < ?2 || '`'"
            }
            Table::Sections => {
                "SELECT COUNT(*) FROM sections
                 WHERE iblock_id = ?1 AND code >= ?2 || '_' AND code < ?2 || '`'"
            }
        }
    }
}

/// Code for a record with the base code `base`. An existing record (`existing` is
/// its id and previous code) keeps its previous code if it starts with `base`
/// (differs by a suffix), as in the previous system; otherwise `base`, `base_1`,
/// `base_2`, …, the first free one in the infoblock. `base_taken` tells whether `base` is
/// taken by another record, if the caller already found that out.
pub(super) async fn settle(
    conn: &mut SqliteConnection,
    table: Table,
    iblock: i64,
    existing: Option<(i64, &str)>,
    base: &str,
    base_taken: Option<bool>,
) -> Result<String, DbError> {
    if let Some((_, old)) = existing.filter(|(_, old)| !base.is_empty() && old.starts_with(base)) {
        return Ok(old.to_owned());
    }
    let existing = existing.map(|(id, _)| id);
    let base_taken = match base_taken {
        Some(known) => known,
        None => taken(conn, table, iblock, existing, base).await?,
    };
    if !base_taken {
        return Ok(base.to_owned());
    }
    let count: i64 = sqlx::query_scalar(table.suffixed_sql())
        .bind(iblock)
        .bind(base)
        .fetch_one(&mut *conn)
        .await?;
    let start = count.max(0) + 1;
    // Small numbers first: they may have been freed by deletions.
    for n in (1..start.min(16)).chain(start..) {
        let code = format!("{base}_{n}");
        if !taken(conn, table, iblock, existing, &code).await? {
            return Ok(code);
        }
    }
    Ok(format!("{base}_{start}"))
}

async fn taken(
    conn: &mut SqliteConnection,
    table: Table,
    iblock: i64,
    existing: Option<i64>,
    code: &str,
) -> Result<bool, DbError> {
    Ok(sqlx::query_scalar(table.taken_sql())
        .bind(iblock)
        .bind(code)
        .bind(existing)
        .fetch_one(&mut *conn)
        .await?)
}
