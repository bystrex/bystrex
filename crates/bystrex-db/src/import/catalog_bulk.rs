//! Prices and stock in batches. A SQLite query through sqlx costs tens of
//! microseconds of overhead, so records accumulate and are written with
//! a few queries per batch through `json_each` rather than a few per record.
//! The meaning is the same as with one-by-one writes: a product's first price in the import
//! replaces its previous price set, and the report tells created from updated.

use std::collections::{HashMap, HashSet};

use bystrex_core::migrate_catalog::{PriceRecord, StockRecord};
use bystrex_core::money::{currency, parse_minor, Fixed};
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::lookups::Lookups;
use super::{iblock_id, ImportReport};
use crate::error::DbError;

pub(super) enum Item {
    Price(PriceRecord),
    Stock(StockRecord),
}

impl Item {
    fn target(&self) -> (&str, &str) {
        match self {
            Item::Price(r) => (&r.iblock, &r.xml_id),
            Item::Stock(r) => (&r.iblock, &r.xml_id),
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Item::Price(_) => "price",
            Item::Stock(_) => "stock",
        }
    }
}

/// A checked record: the element is found, the values are parsed.
enum Ready {
    Price {
        id: i64,
        price_type: i64,
        from: i64,
        to: Option<i64>,
        amount: i64,
        currency: String,
    },
    Stock {
        id: i64,
        store: Option<i64>,
        quantity: i64,
    },
}

/// An uppercase ISO 4217 currency code: the only form that reaches the database.
fn valid_currency(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())
}

/// Writes the accumulated prices and stock and clears `items`.
pub(super) async fn flush(
    conn: &mut SqliteConnection,
    items: &mut Vec<Item>,
    cache: &mut HashMap<String, i64>,
    lookups: &mut Lookups,
    report: &mut ImportReport,
) -> Result<(), DbError> {
    if items.is_empty() {
        return Ok(());
    }
    let items = std::mem::take(items);
    let elements = find_elements(conn, &items, cache).await?;
    let mut stores: HashMap<String, Option<i64>> = HashMap::new();
    let mut ready = Vec::with_capacity(items.len());
    // An element becomes a catalog product only with an accepted record.
    let mut products = Vec::with_capacity(items.len());
    for item in &items {
        let (iblock, xml_id) = item.target();
        let checked = match elements.get(&(iblock.to_owned(), xml_id.to_owned())) {
            Some(Ok(found)) => check(conn, item, found.1, lookups, &mut stores)
                .await?
                .map(|r| (*found, r)),
            Some(Err(why)) => Err(why.clone()),
            None => Err(format!(
                "element \"{xml_id}\" not found in infoblock {iblock}"
            )),
        };
        match checked {
            Ok((found, r)) => {
                products.push(found);
                ready.push(r);
            }
            Err(why) => report.error(format!("{} {xml_id}: {why}", item.kind())),
        }
    }
    lookups.mark_products(conn, &products).await?;
    write_prices(conn, &ready, lookups, report).await?;
    write_stocks(conn, &ready, report).await
}

type Found = HashMap<(String, String), Result<(i64, i64), String>>;

/// Elements of the records: one query per infoblock.
async fn find_elements(
    conn: &mut SqliteConnection,
    items: &[Item],
    cache: &mut HashMap<String, i64>,
) -> Result<Found, DbError> {
    let mut by_iblock: HashMap<&str, HashSet<&str>> = HashMap::new();
    for item in items {
        let (iblock, xml_id) = item.target();
        by_iblock.entry(iblock).or_default().insert(xml_id);
    }
    let mut found = Found::new();
    for (iblock, xml_ids) in by_iblock {
        let Some(iblock_id) = iblock_id(conn, iblock, cache).await? else {
            for xml_id in xml_ids {
                let why = format!("infoblock \"{iblock}\" not found");
                found.insert((iblock.to_owned(), xml_id.to_owned()), Err(why));
            }
            continue;
        };
        let list = serde_json::to_string(&xml_ids)?;
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, xml_id FROM elements WHERE iblock_id = ?1 \
             AND xml_id IN (SELECT value FROM json_each(?2))",
        )
        .bind(iblock_id)
        .bind(list)
        .fetch_all(&mut *conn)
        .await?;
        for (id, xml_id) in rows {
            found.insert((iblock.to_owned(), xml_id), Ok((iblock_id, id)));
        }
    }
    Ok(found)
}

async fn check(
    conn: &mut SqliteConnection,
    item: &Item,
    id: i64,
    lookups: &mut Lookups,
    stores: &mut HashMap<String, Option<i64>>,
) -> Result<Result<Ready, String>, DbError> {
    match item {
        Item::Price(r) => {
            if !valid_currency(&r.currency) {
                return Ok(Err(format!(
                    "currency \"{}\": a three-letter ISO 4217 code is required",
                    r.currency
                )));
            }
            let Some(amount) = parse_minor(&r.amount, &r.currency).filter(|a| *a >= 0) else {
                return Ok(Err(format!(
                    "price \"{}\" is not a number or is below zero",
                    r.amount
                )));
            };
            let from = r.quantity_from.unwrap_or(0);
            if from < 0 || r.quantity_to.is_some_and(|to| to < from) {
                return Ok(Err("invalid quantity range".into()));
            }
            let Some(price_type) = lookups.price_type(conn, &r.price_type).await? else {
                return Ok(Err(format!("price type \"{}\" not found", r.price_type)));
            };
            lookups
                .currency(conn, &r.currency, currency::minor_digits(&r.currency))
                .await?;
            Ok(Ok(Ready::Price {
                id,
                price_type,
                from,
                to: r.quantity_to,
                amount,
                currency: r.currency.clone(),
            }))
        }
        Item::Stock(r) => {
            let Some(quantity) = Fixed::parse(&r.quantity) else {
                return Ok(Err(format!("quantity \"{}\" is not a number", r.quantity)));
            };
            let store = match &r.store {
                None => None,
                Some(xml) => {
                    if !stores.contains_key(xml) {
                        let id: Option<i64> =
                            sqlx::query_scalar("SELECT id FROM catalog_stores WHERE xml_id = ?1")
                                .bind(xml)
                                .fetch_optional(&mut *conn)
                                .await?;
                        stores.insert(xml.clone(), id);
                    }
                    match stores.get(xml).copied().flatten() {
                        Some(id) => Some(id),
                        None => return Ok(Err(format!("warehouse \"{xml}\" not found"))),
                    }
                }
            };
            Ok(Ok(Ready::Stock {
                id,
                store,
                quantity: quantity.0,
            }))
        }
    }
}

async fn write_prices(
    conn: &mut SqliteConnection,
    ready: &[Ready],
    lookups: &mut Lookups,
    report: &mut ImportReport,
) -> Result<(), DbError> {
    // Products with prices in order of appearance; the price set of the previous
    // batch's last product is already cleared, so its prices continue.
    let mut order: Vec<i64> = Vec::new();
    for r in ready {
        if let Ready::Price { id, .. } = r {
            if order.last() != Some(id) && !order.contains(id) {
                order.push(*id);
            }
        }
    }
    let Some(&last) = order.last() else {
        return Ok(());
    };
    let carried = lookups.priced;
    let clear: Vec<i64> = order
        .iter()
        .copied()
        .filter(|id| Some(*id) != carried)
        .collect();
    let mut before: HashSet<(i64, i64, i64)> = HashSet::new();
    if let Some(id) = carried {
        before.extend(lookups.before.iter().map(|(t, f)| (id, *t, *f)));
    }
    if !clear.is_empty() {
        let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
            "DELETE FROM catalog_prices WHERE element_id IN (SELECT value FROM json_each(?1)) \
             RETURNING element_id, price_type_id, quantity_from",
        )
        .bind(serde_json::to_string(&clear)?)
        .fetch_all(&mut *conn)
        .await?;
        before.extend(rows);
    }
    let mut rows: Vec<Value> = Vec::new();
    for r in ready {
        if let Ready::Price {
            id,
            price_type,
            from,
            to,
            amount,
            currency,
        } = r
        {
            report.count("price", !before.contains(&(*id, *price_type, *from)));
            rows.push(json!([id, price_type, from, to, amount, currency]));
        }
    }
    sqlx::query(
        "INSERT INTO catalog_prices (element_id, price_type_id, quantity_from, quantity_to, amount, currency)
         SELECT value ->> 0, value ->> 1, value ->> 2, value ->> 3, value ->> 4, value ->> 5
         FROM json_each(?1) WHERE true
         ON CONFLICT(element_id, price_type_id, quantity_from) DO UPDATE
         SET quantity_to = excluded.quantity_to, amount = excluded.amount, currency = excluded.currency",
    )
    .bind(Value::Array(rows).to_string())
    .execute(&mut *conn)
    .await?;
    lookups.priced = Some(last);
    lookups.before = before
        .into_iter()
        .filter(|(id, _, _)| *id == last)
        .map(|(_, t, f)| (t, f))
        .collect();
    Ok(())
}

async fn write_stocks(
    conn: &mut SqliteConnection,
    ready: &[Ready],
    report: &mut ImportReport,
) -> Result<(), DbError> {
    let mut general: Vec<Value> = Vec::new();
    let mut by_store: Vec<(i64, i64, i64)> = Vec::new();
    for r in ready {
        match r {
            Ready::Stock {
                id,
                store: None,
                quantity,
            } => general.push(json!([id, quantity])),
            Ready::Stock {
                id,
                store: Some(store),
                quantity,
            } => by_store.push((*id, *store, *quantity)),
            Ready::Price { .. } => {}
        }
    }
    if !general.is_empty() {
        for _ in &general {
            report.count("stock", false);
        }
        // A product repeated in a batch: the last one wins, as with one-by-one writes.
        sqlx::query(
            "UPDATE catalog_products SET quantity_e4 = j.q FROM \
               (SELECT value ->> 0 AS id, value ->> 1 AS q, MAX(key) FROM json_each(?1) GROUP BY value ->> 0) AS j \
             WHERE catalog_products.element_id = j.id",
        )
        .bind(Value::Array(general).to_string())
        .execute(&mut *conn)
        .await?;
    }
    if by_store.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = by_store.iter().map(|(id, _, _)| *id).collect();
    let mut existed: HashSet<(i64, i64)> = sqlx::query_as(
        "SELECT element_id, store_id FROM catalog_store_amounts \
         WHERE element_id IN (SELECT value FROM json_each(?1))",
    )
    .bind(serde_json::to_string(&ids)?)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect();
    let mut rows = Vec::with_capacity(by_store.len());
    for (id, store, quantity) in by_store {
        report.count("stock", existed.insert((id, store)));
        rows.push(json!([id, store, quantity]));
    }
    sqlx::query(
        "INSERT INTO catalog_store_amounts (element_id, store_id, quantity_e4)
         SELECT value ->> 0, value ->> 1, value ->> 2 FROM json_each(?1) WHERE true
         ON CONFLICT(element_id, store_id) DO UPDATE SET quantity_e4 = excluded.quantity_e4",
    )
    .bind(Value::Array(rows).to_string())
    .execute(&mut *conn)
    .await?;
    Ok(())
}
