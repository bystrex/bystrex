//! The price of a basket row: the base price type, the quantity tier, the basket
//! currency. Prices are read on every basket view, so a changed catalog price
//! reaches the basket at once, as in Bitrix before checkout.

use bystrex_core::money::Fixed;

use crate::catalog::currency;
use crate::error::DbError;
use crate::pool::Db;

/// A unit price in minor units of the basket currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct UnitPrice {
    pub amount: i64,
}

/// The base price type: marked as base, otherwise the first by sort. The
/// catalog import marks the first imported type as base.
pub(crate) async fn base_type(db: &Db) -> Result<Option<i64>, DbError> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM catalog_price_types ORDER BY is_base DESC, sort, id LIMIT 1",
    )
    .fetch_optional(db.read())
    .await?)
}

/// The basket currency: the base currency of the catalog.
pub(crate) async fn basket_currency(db: &Db) -> Result<String, DbError> {
    Ok(currency::base(db)
        .await?
        .unwrap_or_else(|| "RUB".to_owned()))
}

/// The unit price of an element for the quantity, converted to `to` by today's
/// rate. `None`: no price of the base type for this quantity, or no rate.
pub(crate) async fn unit_price(
    db: &Db,
    element: i64,
    quantity: Fixed,
    to: &str,
    date: &str,
) -> Result<Option<UnitPrice>, DbError> {
    let Some(price_type) = base_type(db).await? else {
        return Ok(None);
    };
    // Tiers are whole units: `quantity_from ≤ quantity ≤ quantity_to`.
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT amount, currency FROM catalog_prices
         WHERE element_id = ?1 AND price_type_id = ?2
           AND quantity_from * 10000 <= ?3
           AND (quantity_to IS NULL OR quantity_to * 10000 >= ?3)
         ORDER BY quantity_from DESC LIMIT 1",
    )
    .bind(element)
    .bind(price_type)
    .bind(quantity.0)
    .fetch_optional(db.read())
    .await?;
    let Some((amount, from)) = row else {
        return Ok(None);
    };
    Ok(currency::convert(db, amount, &from, to, date)
        .await?
        .map(|amount| UnitPrice { amount }))
}

/// Final rounding (the default Bitrix mode "round the final price"): the
/// catalog price and the price after rules are rounded by the rules of the base
/// price type, and row sums recomputed.
pub(crate) async fn round_items(
    db: &Db,
    currency: &str,
    items: &mut [super::Item],
) -> Result<(), DbError> {
    let Some(price_type) = base_type(db).await? else {
        return Ok(());
    };
    let rules = crate::catalog::rounding::rules_of(db, price_type).await?;
    if rules.is_empty() {
        return Ok(());
    }
    let digits = bystrex_core::money::currency::minor_digits(currency);
    let round = |p: i64| bystrex_core::money::rounding::round(p, digits, &rules);
    for item in items {
        item.base_price = item.base_price.map(round);
        item.price = item.price.map(round);
        item.sum = item.price.and_then(|p| line_sum(p, item.quantity));
    }
    Ok(())
}

/// `unit × quantity`, half up to a minor unit. `None` on overflow.
pub(crate) fn line_sum(unit: i64, quantity: Fixed) -> Option<i64> {
    let product = i128::from(unit) * i128::from(quantity.0);
    let half = if product >= 0 { 5_000 } else { -5_000 };
    i64::try_from((product + half) / 10_000).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_round_half_up() {
        assert_eq!(line_sum(499_000, Fixed(20_000)), Some(998_000));
        // 2.5 × 0.33 = 0.825 → 0.83
        assert_eq!(line_sum(250, Fixed(3_300)), Some(83));
        assert_eq!(line_sum(i64::MAX, Fixed(20_000)), None);
    }
}
