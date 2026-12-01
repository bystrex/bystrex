//! Lookups that prices and stock repeat for every record: price type,
//! currency, catalog infoblock, product. They are cached for the duration of the import.
//! Nothing stored here grows with the number of products: there are only a few price types,
//! currencies and infoblocks, and of products only the current one is remembered, since records
//! of one offer come in a row.

use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::catalog::mark_iblock;
use crate::error::DbError;

const MAX_SECTIONS: usize = 16_384;

#[derive(Default)]
pub(super) struct Lookups {
    /// The product whose prices are being replaced now, and the previous keys of its prices
    /// (type, "from"), so the report tells an updated price from a new one.
    pub(super) priced: Option<i64>,
    pub(super) before: HashSet<(i64, i64)>,
    price_types: HashMap<String, i64>,
    currencies: HashSet<String>,
    iblocks: HashSet<i64>,
    /// Sections by external code: (infoblock, code) → id. There are few sections,
    /// but there is still a limit, so a hostile file cannot inflate memory.
    sections: HashMap<(i64, String), i64>,
    /// Batch elements loaded in advance.
    pub(super) known: super::known::Known,
}

impl Lookups {
    /// A price type may have changed: price type lookups are forgotten.
    pub(super) fn price_types_changed(&mut self) {
        self.price_types.clear();
    }

    /// A section was written: previous lookups may be stale.
    pub(super) fn sections_changed(&mut self) {
        self.sections.clear();
    }

    pub(super) async fn section(
        &mut self,
        conn: &mut SqliteConnection,
        iblock: i64,
        xml_id: &str,
    ) -> Result<Option<i64>, DbError> {
        if let Some(id) = self.sections.get(&(iblock, xml_id.to_owned())) {
            return Ok(Some(*id));
        }
        let id = super::section_id(conn, iblock, xml_id).await?;
        if let Some(id) = id {
            if self.sections.len() >= MAX_SECTIONS {
                self.sections.clear();
            }
            self.sections.insert((iblock, xml_id.to_owned()), id);
        }
        Ok(id)
    }

    pub(super) async fn price_type(
        &mut self,
        conn: &mut SqliteConnection,
        xml_id: &str,
    ) -> Result<Option<i64>, DbError> {
        if let Some(id) = self.price_types.get(xml_id) {
            return Ok(Some(*id));
        }
        let id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM catalog_price_types WHERE xml_id = ?1")
                .bind(xml_id)
                .fetch_optional(&mut *conn)
                .await?;
        if let Some(id) = id {
            self.price_types.insert(xml_id.to_owned(), id);
        }
        Ok(id)
    }

    /// A currency from the import appears without a rate: conversion by it refuses
    /// until a rate is set, rather than treating a dollar as a rouble.
    pub(super) async fn currency(
        &mut self,
        conn: &mut SqliteConnection,
        code: &str,
        digits: u32,
    ) -> Result<(), DbError> {
        if self.currencies.contains(code) {
            return Ok(());
        }
        sqlx::query(
            "INSERT OR IGNORE INTO catalog_currencies (code, digits, rate_e4) VALUES (?1, ?2, 0)",
        )
        .bind(code)
        .bind(i64::from(digits))
        .execute(&mut *conn)
        .await?;
        self.currencies.insert(code.to_owned());
        Ok(())
    }

    /// Elements `(infoblock, element)` become catalog products, and their
    /// infoblocks become catalog infoblocks. One query per batch.
    pub(super) async fn mark_products(
        &mut self,
        conn: &mut SqliteConnection,
        items: &[(i64, i64)],
    ) -> Result<(), DbError> {
        if items.is_empty() {
            return Ok(());
        }
        for (iblock, _) in items {
            self.mark_iblock(conn, *iblock).await?;
        }
        let ids: Vec<i64> = items.iter().map(|(_, id)| *id).collect();
        sqlx::query(
            "INSERT OR IGNORE INTO catalog_products (element_id) SELECT value FROM json_each(?1)",
        )
        .bind(serde_json::to_string(&ids)?)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }

    async fn mark_iblock(
        &mut self,
        conn: &mut SqliteConnection,
        iblock: i64,
    ) -> Result<(), DbError> {
        if !self.iblocks.contains(&iblock) {
            let parent: Option<i64> = sqlx::query_scalar(
                "SELECT parent_iblock_id FROM catalog_iblocks WHERE iblock_id = ?1",
            )
            .bind(iblock)
            .fetch_optional(&mut *conn)
            .await?
            .flatten();
            mark_iblock(conn, iblock, parent).await?;
            self.iblocks.insert(iblock);
        }
        Ok(())
    }
}
