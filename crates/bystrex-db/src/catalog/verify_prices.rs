//! Price check for `bystrex migrate verify --export`: every `price` record of
//! the export must be in the catalog with the same amount and currency.
//! The export is read record by record, never whole.

use bystrex_core::migrate::{Reader, Record};
use bystrex_core::money::parse_minor;
use serde::Serialize;

use crate::{Db, DbError};

/// A report keeps at most this many differences; the count goes on.
const MAX_LISTED: usize = 1000;

/// One price that differs from the export.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PriceDiff {
    pub iblock: String,
    pub xml_id: String,
    pub price_type: String,
    pub quantity_from: i64,
    /// `4990.00 RUB` as in the export.
    pub expected: String,
    /// What the catalog has, `None` when the price is missing.
    pub actual: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PriceCheck {
    pub checked: usize,
    pub differing: usize,
    pub diffs: Vec<PriceDiff>,
}

fn text(minor: i64, iso: &str) -> String {
    let digits = bystrex_core::money::currency::minor_digits(iso);
    if digits == 0 {
        return format!("{minor} {iso}");
    }
    let div = 10_i64.pow(digits).unsigned_abs();
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    format!(
        "{sign}{}.{:0w$} {iso}",
        abs / div,
        abs % div,
        w = digits as usize
    )
}

/// Compares the prices of an export with the catalog.
pub async fn check(db: &Db, reader: Reader) -> Result<PriceCheck, DbError> {
    let mut out = PriceCheck::default();
    for record in reader {
        let Record::Price(p) = record? else { continue };
        out.checked += 1;
        let from = p.quantity_from.unwrap_or(0);
        let currency = p.currency.trim().to_ascii_uppercase();
        let expected_minor = parse_minor(&p.amount, &currency);
        let found: Option<(i64, String)> = sqlx::query_as(
            "SELECT p.amount, p.currency FROM catalog_prices p
             JOIN elements e ON e.id = p.element_id
             JOIN iblocks i ON i.id = e.iblock_id
             JOIN catalog_price_types t ON t.id = p.price_type_id
             WHERE i.code = ?1 AND e.xml_id = ?2 AND t.xml_id = ?3 AND p.quantity_from = ?4",
        )
        .bind(&p.iblock)
        .bind(&p.xml_id)
        .bind(&p.price_type)
        .bind(from)
        .fetch_optional(db.read())
        .await?;
        let same = match (&found, expected_minor) {
            (Some((amount, cur)), Some(want)) => *amount == want && *cur == currency,
            _ => false,
        };
        if same {
            continue;
        }
        out.differing += 1;
        if out.diffs.len() < MAX_LISTED {
            out.diffs.push(PriceDiff {
                expected: match expected_minor {
                    Some(m) => text(m, &currency),
                    None => format!("{} {currency}", p.amount),
                },
                actual: found.map(|(a, c)| text(a, &c)),
                iblock: p.iblock,
                xml_id: p.xml_id,
                price_type: p.price_type,
                quantity_from: from,
            });
        }
    }
    Ok(out)
}
