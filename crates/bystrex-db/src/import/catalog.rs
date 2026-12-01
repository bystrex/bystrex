//! "Catalog" module records: price types, warehouses, offers. Prices and stock
//! are written in batches, see `catalog_bulk`.

use std::collections::HashMap;

use bystrex_core::migrate::Record;
use bystrex_core::migrate_catalog::{OfferRecord, PriceTypeRecord, StoreRecord};
use sqlx::SqliteConnection;

use super::element::put_element;
use super::lookups::Lookups;
use super::{iblock_id, ImportReport, Put};
use crate::catalog::mark_iblock;
use crate::error::DbError;

/// Writes a catalog record; a record of another kind is returned back.
pub(super) async fn apply(
    conn: &mut SqliteConnection,
    record: Record,
    cache: &mut HashMap<String, i64>,
    lookups: &mut Lookups,
    now: &str,
    report: &mut ImportReport,
    options: super::Options,
) -> Result<Option<Record>, DbError> {
    let (kind, key, put) = match record {
        Record::PriceType(r) => ("price_type", r.xml_id.clone(), {
            lookups.price_types_changed();
            put_price_type(conn, &r).await?
        }),
        Record::Store(r) => ("store", r.xml_id.clone(), put_store(conn, &r).await?),
        Record::Offer(r) => (
            "offer",
            r.element.xml_id.clone(),
            put_offer(conn, &r, cache, lookups, now, options).await?,
        ),
        other => return Ok(Some(other)),
    };
    match put {
        Ok(created) => report.count(kind, created),
        Err(why) => report.error(format!("{kind} {key}: {why}")),
    }
    Ok(None)
}

async fn put_price_type(conn: &mut SqliteConnection, r: &PriceTypeRecord) -> Put {
    if r.xml_id.is_empty() || r.name.trim().is_empty() {
        return Ok(Err("xml_id and name are required".into()));
    }
    // A price type is looked up by external code, then by name among types without a code.
    let mut id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM catalog_price_types WHERE xml_id = ?1")
            .bind(&r.xml_id)
            .fetch_optional(&mut *conn)
            .await?;
    if id.is_none() {
        id = sqlx::query_scalar(
            "SELECT id FROM catalog_price_types WHERE xml_id IS NULL AND name = ?1",
        )
        .bind(&r.name)
        .fetch_optional(&mut *conn)
        .await?;
    }
    let created = id.is_none();
    let id: i64 = match id {
        Some(id) => {
            sqlx::query("UPDATE catalog_price_types SET xml_id = ?2, name = ?3, code = ?4, sort = ?5 WHERE id = ?1")
                .bind(id)
                .bind(&r.xml_id)
                .bind(&r.name)
                .bind(&r.code)
                .bind(r.sort)
                .execute(&mut *conn)
                .await?;
            id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO catalog_price_types (xml_id, code, name, sort) VALUES (?1, ?2, ?3, ?4) RETURNING id",
            )
            .bind(&r.xml_id)
            .bind(&r.code)
            .bind(&r.name)
            .bind(r.sort)
            .fetch_one(&mut *conn)
            .await?
        }
    };
    // There is one base price type; the catalog's first type becomes the base on its own.
    let has_base: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM catalog_price_types WHERE is_base = 1)")
            .fetch_one(&mut *conn)
            .await?;
    if r.base || !has_base {
        sqlx::query("UPDATE catalog_price_types SET is_base = (id = ?1)")
            .bind(id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(Ok(created))
}

async fn put_store(conn: &mut SqliteConnection, r: &StoreRecord) -> Put {
    if r.xml_id.is_empty() || r.name.trim().is_empty() {
        return Ok(Err("xml_id and name are required".into()));
    }
    let existed: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM catalog_stores WHERE xml_id = ?1)")
            .bind(&r.xml_id)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query(
        "INSERT INTO catalog_stores (xml_id, name, active, sort) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(xml_id) DO UPDATE SET name = excluded.name, active = excluded.active, sort = excluded.sort",
    )
    .bind(&r.xml_id)
    .bind(&r.name)
    .bind(r.active)
    .bind(r.sort)
    .execute(&mut *conn)
    .await?;
    Ok(Ok(!existed))
}

/// Element ID by infoblock code and `xml_id`; the inner `Err` says what was not found.
async fn element(
    conn: &mut SqliteConnection,
    iblock: &str,
    xml_id: &str,
    cache: &mut HashMap<String, i64>,
) -> Result<Result<(i64, i64), String>, DbError> {
    let Some(iblock_id) = iblock_id(conn, iblock, cache).await? else {
        return Ok(Err(format!("infoblock \"{iblock}\" not found")));
    };
    let id: Option<i64> =
        sqlx::query_scalar("SELECT id FROM elements WHERE iblock_id = ?1 AND xml_id = ?2")
            .bind(iblock_id)
            .bind(xml_id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(id
        .map(|id| (iblock_id, id))
        .ok_or_else(|| format!("element \"{xml_id}\" not found in infoblock {iblock}")))
}

async fn put_offer(
    conn: &mut SqliteConnection,
    r: &OfferRecord,
    cache: &mut HashMap<String, i64>,
    lookups: &mut Lookups,
    now: &str,
    options: super::Options,
) -> Put {
    if r.product_iblock == r.element.iblock {
        return Ok(Err(
            "the offers infoblock must differ from the products infoblock".into(),
        ));
    }
    let (product_iblock, product) =
        match element(conn, &r.product_iblock, &r.product_xml_id, cache).await? {
            Ok(found) => found,
            Err(why) => return Ok(Err(format!("product: {why}"))),
        };
    let created = match put_element(conn, &r.element, cache, lookups, now, options).await? {
        Ok(created) => created,
        Err(why) => return Ok(Err(why)),
    };
    let (offers_iblock, offer) =
        match element(conn, &r.element.iblock, &r.element.xml_id, cache).await? {
            Ok(found) => found,
            Err(why) => return Ok(Err(why)),
        };
    mark_iblock(conn, product_iblock, None).await?;
    mark_iblock(conn, offers_iblock, Some(product_iblock)).await?;
    sqlx::query("INSERT OR IGNORE INTO catalog_products (element_id) VALUES (?1)")
        .bind(product)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO catalog_products (element_id, parent_id) VALUES (?1, ?2)
         ON CONFLICT(element_id) DO UPDATE SET parent_id = excluded.parent_id",
    )
    .bind(offer)
    .bind(product)
    .execute(&mut *conn)
    .await?;
    Ok(Ok(created))
}
