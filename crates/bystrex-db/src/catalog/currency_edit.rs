//! Editing currencies from the admin: currency parameters, deletion, listing and deleting
//! rates. Adding a rate with checks is [`super::currency::add_rate`].

use bystrex_core::money::Fixed;
use serde::Serialize;
use sqlx::FromRow;

use super::currency::{get, valid_code};
use crate::error::DbError;
use crate::pool::Db;

/// Currency form fields. Empty format fields mean the default format for the code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CurrencyInput {
    pub code: String,
    /// Digits in minor units; set only on creation: prices are already
    /// stored in minor units and would change meaning.
    pub digits: u32,
    pub nominal: i64,
    /// Default rate to the base, as typed by a person: "90.50".
    pub rate: String,
    pub sort: i64,
    pub template: Option<String>,
    pub dec_point: Option<String>,
    pub thousands_sep: Option<String>,
    pub decimals: Option<u32>,
    pub hide_zero: Option<bool>,
}

/// A dated rate: a row of the rates list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct RateRow {
    pub code: String,
    /// The base currency the rate is set against.
    pub base: String,
    pub date: String,
    pub nominal: i64,
    pub rate_e4: i64,
}

impl RateRow {
    pub fn rate(&self) -> Fixed {
        Fixed(self.rate_e4)
    }
}

/// The longest format field: a template with an HTML entity like `&#8381;`.
const MAX_FORMAT: usize = 64;

fn check_format(value: &Option<String>, what: &str, errors: &mut Vec<String>) {
    if value
        .as_ref()
        .is_some_and(|v| v.chars().count() > MAX_FORMAT)
    {
        errors.push(format!("{what}: no longer than {MAX_FORMAT} characters"));
    }
}

/// Saves a currency: `Ok(Err(errors))` means the form failed validation.
/// `create` means a new currency; an existing one keeps its code and digits.
pub async fn save(
    db: &Db,
    input: &CurrencyInput,
    create: bool,
) -> Result<Result<(), Vec<String>>, DbError> {
    let mut errors = Vec::new();
    if !valid_code(&input.code) {
        errors.push("The currency code is 1 to 3 ASCII letters, for example USD".to_owned());
    }
    let existing = get(db, &input.code).await?;
    match (&existing, create) {
        (Some(_), true) => errors.push(format!("Currency {} already exists", input.code)),
        (None, false) => errors.push(format!("Currency {} does not exist", input.code)),
        _ => {}
    }
    if create && input.digits > 6 {
        errors.push("Digits in minor units: from 0 to 6".to_owned());
    }
    if input.nominal <= 0 {
        errors.push("Invalid nominal".to_owned());
    }
    let is_base = existing.as_ref().is_some_and(|c| c.is_base);
    // An empty rate for a new currency means "no rate": conversion refuses instead of using 1:1.
    let rate = match Fixed::parse(&input.rate) {
        Some(r) if r.0 > 0 => r,
        _ if input.rate.trim().is_empty() && !is_base => Fixed(0),
        _ => {
            errors.push("Invalid rate".to_owned());
            Fixed(0)
        }
    };
    if input.decimals.is_some_and(|d| d > 6) {
        errors.push("Decimals in output: from 0 to 6".to_owned());
    }
    check_format(&input.template, "Template", &mut errors);
    check_format(&input.dec_point, "Decimal separator", &mut errors);
    check_format(&input.thousands_sep, "Thousands separator", &mut errors);
    if input.template.as_ref().is_some_and(|t| !t.contains('#')) {
        errors.push("The template needs a # sign in place of the number".to_owned());
    }
    if !errors.is_empty() {
        return Ok(Err(errors));
    }
    // The base currency's rate to itself is always 1/1.
    let (nominal, rate) = if is_base {
        (1, Fixed::ONE)
    } else {
        (input.nominal, rate)
    };
    // Digits are set only on creation: on update `?2` writes the same value.
    let sql = if create {
        "INSERT INTO catalog_currencies (code, digits, nominal, rate_e4, sort, template, dec_point,
             thousands_sep, decimals, hide_zero)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
    } else {
        "UPDATE catalog_currencies SET digits = ?2, nominal = ?3, rate_e4 = ?4, sort = ?5,
             template = ?6, dec_point = ?7, thousands_sep = ?8, decimals = ?9, hide_zero = ?10
         WHERE code = ?1"
    };
    let digits = match &existing {
        Some(c) if !create => c.digits,
        _ => i64::from(input.digits),
    };
    sqlx::query(sql)
        .bind(&input.code)
        .bind(digits)
        .bind(nominal)
        .bind(rate.0)
        .bind(input.sort)
        .bind(&input.template)
        .bind(&input.dec_point)
        .bind(&input.thousands_sep)
        .bind(input.decimals.map(i64::from))
        .bind(input.hide_zero)
        .execute(db.write())
        .await?;
    Ok(Ok(()))
}

/// Deletes a currency with its rates. Refused for the base currency or a currency
/// in which prices are set.
pub async fn delete(db: &Db, code: &str) -> Result<Result<(), String>, DbError> {
    let Some(currency) = get(db, code).await? else {
        return Ok(Ok(()));
    };
    if currency.is_base {
        return Ok(Err("The base currency cannot be deleted".into()));
    }
    let mut tx = db.write().begin().await?;
    let used: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM catalog_prices WHERE currency = ?1)")
            .bind(code)
            .fetch_one(&mut *tx)
            .await?;
    if used {
        return Ok(Err(format!("Currency {code} has product prices")));
    }
    // And rates to it if it was the base: otherwise they would come back to life if a currency
    // with the same code became the base again.
    sqlx::query("DELETE FROM catalog_currency_rates WHERE code = ?1 OR base = ?1")
        .bind(code)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM catalog_currencies WHERE code = ?1")
        .bind(code)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Ok(()))
}

/// Dated rates, newest first; `code` limits them to one currency.
pub async fn rates(db: &Db, code: Option<&str>, limit: i64) -> Result<Vec<RateRow>, DbError> {
    Ok(sqlx::query_as(
        "SELECT code, base, date, nominal, rate_e4 FROM catalog_currency_rates
         WHERE ?1 IS NULL OR code = ?1 ORDER BY date DESC, code LIMIT ?2",
    )
    .bind(code)
    .bind(limit)
    .fetch_all(db.read())
    .await?)
}

/// Deletes a dated rate against the base `base`: `false` if there was none.
pub async fn delete_rate(db: &Db, code: &str, base: &str, date: &str) -> Result<bool, DbError> {
    let done = sqlx::query(
        "DELETE FROM catalog_currency_rates WHERE code = ?1 AND base = ?2 AND date = ?3",
    )
    .bind(code)
    .bind(base)
    .bind(date)
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() > 0)
}
