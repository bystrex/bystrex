//! Catalog currencies: base currency, dated rates, conversion and price format.
//!
//! A rate is stored as a pair of integers: the nominal and the rate to the base in 1/10⁴
//! (`rate_e4`). The default rate lives in the currency itself, dated rates in
//! `catalog_currency_rates`; for a date the latest rate no later than it is used.

use bystrex_core::money::format::{self, Format};
use bystrex_core::money::rate::{self, convert_minor};
use bystrex_core::money::{Fixed, Rate};
use serde::Serialize;
use sqlx::FromRow;

use crate::error::DbError;
use crate::pool::Db;

/// The currency's output format; `NULL` means the default format for the code.
pub(super) const SCHEMA: &str = r#"
ALTER TABLE catalog_currencies ADD COLUMN template TEXT;
ALTER TABLE catalog_currencies ADD COLUMN dec_point TEXT;
ALTER TABLE catalog_currencies ADD COLUMN thousands_sep TEXT;
ALTER TABLE catalog_currencies ADD COLUMN decimals INTEGER;
ALTER TABLE catalog_currencies ADD COLUMN hide_zero INTEGER;
"#;

/// A dated rate remembers the base currency it was set against: after the base changes,
/// earlier rates no longer apply. Records from before the migration belong to the current base.
pub(super) const RATES_BASE: &str = r#"
CREATE TABLE catalog_currency_rates_v2 (
    code    TEXT NOT NULL REFERENCES catalog_currencies(code) ON DELETE CASCADE,
    base    TEXT NOT NULL,
    date    TEXT NOT NULL,
    nominal INTEGER NOT NULL,
    rate_e4 INTEGER NOT NULL,
    PRIMARY KEY (code, base, date)
) WITHOUT ROWID;
INSERT INTO catalog_currency_rates_v2 (code, base, date, nominal, rate_e4)
SELECT code, COALESCE((SELECT code FROM catalog_currencies WHERE is_base = 1), ''),
       date, nominal, rate_e4
FROM catalog_currency_rates;
DROP TABLE catalog_currency_rates;
ALTER TABLE catalog_currency_rates_v2 RENAME TO catalog_currency_rates;
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Currency {
    pub code: String,
    /// Digits in minor units: 2 for the rouble, 0 for the yen.
    pub digits: i64,
    pub is_base: bool,
    pub nominal: i64,
    pub rate_e4: i64,
    pub sort: i64,
    pub template: Option<String>,
    pub dec_point: Option<String>,
    pub thousands_sep: Option<String>,
    pub decimals: Option<i64>,
    pub hide_zero: Option<bool>,
}

impl Currency {
    /// Output format: the set fields on top of the default format for the code.
    pub fn format(&self) -> Format {
        let base = default_format(&self.code);
        Format {
            template: self.template.clone().unwrap_or(base.template),
            dec_point: self.dec_point.clone().unwrap_or(base.dec_point),
            thousands_sep: self.thousands_sep.clone().unwrap_or(base.thousands_sep),
            decimals: self
                .decimals
                .and_then(|d| u32::try_from(d).ok())
                .map_or(base.decimals, |d| d.min(6)),
            hide_zero: self.hide_zero.unwrap_or(base.hide_zero),
        }
    }

    fn default_rate(&self) -> Rate {
        Rate::new(self.nominal, Fixed(self.rate_e4))
    }
}

/// Default format: rouble "1 234,50 ₽", dollar "$1,234.50",
/// euro "1 234,50 €", others the number and the code.
pub fn default_format(code: &str) -> Format {
    let (template, dec, sep) = match code {
        "RUB" => ("# ₽", ",", " "),
        "USD" => ("$#", ".", ","),
        "EUR" => ("# €", ",", " "),
        _ => ("", ".", " "),
    };
    Format {
        template: if template.is_empty() {
            format!("# {code}")
        } else {
            template.to_owned()
        },
        dec_point: dec.to_owned(),
        thousands_sep: sep.to_owned(),
        ..Format::default()
    }
}

const FIELDS: &str = "code, digits, is_base, nominal, rate_e4, sort, template, dec_point, \
                      thousands_sep, decimals, hide_zero";

/// Currency code: 1 to 3 uppercase Latin letters.
pub fn valid_code(code: &str) -> bool {
    (1..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase())
}

pub async fn list(db: &Db) -> Result<Vec<Currency>, DbError> {
    let sql = format!("SELECT {FIELDS} FROM catalog_currencies ORDER BY sort, code");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(db.read())
        .await?)
}

pub async fn get(db: &Db, code: &str) -> Result<Option<Currency>, DbError> {
    let sql = format!("SELECT {FIELDS} FROM catalog_currencies WHERE code = ?1");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(code)
        .fetch_optional(db.read())
        .await?)
}

/// Base currency code (`CCurrency::GetBaseCurrency`).
pub async fn base(db: &Db) -> Result<Option<String>, DbError> {
    Ok(
        sqlx::query_scalar("SELECT code FROM catalog_currencies WHERE is_base = 1 LIMIT 1")
            .fetch_optional(db.read())
            .await?,
    )
}

/// Makes a currency the base (`CCurrency::SetBaseCurrency`). Default rates of
/// the other currencies are recalculated to the new base; dated rates stay
/// with the previous base and no longer take part in conversion. `Ok(Err(text))` is a refusal:
/// the currency does not exist or has no rate to calculate from.
pub async fn set_base(db: &Db, code: &str) -> Result<Result<(), String>, DbError> {
    let mut tx = db.write().begin().await?;
    let sql = format!("SELECT {FIELDS} FROM catalog_currencies");
    let all: Vec<Currency> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(&mut *tx)
        .await?;
    let Some(new) = all.iter().find(|c| c.code == code) else {
        return Ok(Err(format!("Currency {code} does not exist")));
    };
    if new.is_base {
        return Ok(Ok(()));
    }
    let base_rate = new.default_rate();
    if rate::factor(base_rate, Rate::BASE).is_none() {
        return Ok(Err(format!(
            "Currency {code} has no default rate: rates cannot be recalculated to it"
        )));
    }
    for c in &all {
        let own = if c.is_base {
            Rate::BASE
        } else {
            c.default_rate()
        };
        // A currency without a rate stays without a rate.
        let next = rate::rebase(own, base_rate).unwrap_or(Rate::new(c.nominal, Fixed(0)));
        let next = if c.code == code { Rate::BASE } else { next };
        sqlx::query(
            "UPDATE catalog_currencies SET is_base = (code = ?1), nominal = ?2, rate_e4 = ?3
             WHERE code = ?4",
        )
        .bind(code)
        .bind(next.nominal)
        .bind(next.rate.0)
        .bind(&c.code)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Ok(()))
}

/// Adds a rate for a date (`CCurrencyRates::Add`). `Ok(Err(text))` is a refusal
/// with the reason, as in the previous system.
pub async fn add_rate(
    db: &Db,
    code: &str,
    date: &str,
    nominal: i64,
    rate: &str,
) -> Result<Result<(), String>, DbError> {
    let Some(currency) = get(db, code).await? else {
        return Ok(Err("No currency specified".into()));
    };
    if currency.is_base {
        return Ok(Err("Cannot create a rate for the base currency".into()));
    }
    if date.is_empty() {
        return Ok(Err("No date specified".into()));
    }
    let valid: bool = sqlx::query_scalar("SELECT date(?1) IS ?1")
        .bind(date)
        .fetch_one(db.read())
        .await?;
    if !valid {
        return Ok(Err("Invalid date format".into()));
    }
    if nominal <= 0 {
        return Ok(Err("Invalid nominal".into()));
    }
    if rate.trim().is_empty() {
        return Ok(Err("No rate set".into()));
    }
    let Some(rate) = Fixed::parse(rate).filter(|r| r.0 > 0) else {
        return Ok(Err("Invalid rate".into()));
    };
    let done = sqlx::query(
        "INSERT OR IGNORE INTO catalog_currency_rates (code, base, date, nominal, rate_e4)
         SELECT ?1, b.code, ?2, ?3, ?4 FROM catalog_currencies b WHERE b.is_base = 1",
    )
    .bind(code)
    .bind(date)
    .bind(nominal)
    .bind(rate.0)
    .execute(db.write())
    .await?;
    if done.rows_affected() == 0 {
        return Ok(Err("Perhaps a rate is already set for this date.".into()));
    }
    Ok(Ok(()))
}

/// Currency rate for the date `YYYY-MM-DD`: the latest no later than it, otherwise
/// the default rate. The base currency has 1/1.
pub async fn rate_on(db: &Db, currency: &Currency, date: &str) -> Result<Rate, DbError> {
    if currency.is_base {
        return Ok(Rate::BASE);
    }
    let row: Option<(i64, i64)> = sqlx::query_as(
        "SELECT r.nominal, r.rate_e4 FROM catalog_currency_rates r
         JOIN catalog_currencies b ON b.is_base = 1 AND b.code = r.base
         WHERE r.code = ?1 AND r.date <= ?2 ORDER BY r.date DESC LIMIT 1",
    )
    .bind(&currency.code)
    .bind(date)
    .fetch_optional(db.read())
    .await?;
    Ok(row.map_or(currency.default_rate(), |(nominal, rate)| {
        Rate::new(nominal, Fixed(rate))
    }))
}

/// An amount in minor units of `from` converted to minor units of `to` by the rates
/// for the date. `None` means no such currency or rate.
pub async fn convert(
    db: &Db,
    amount: i64,
    from: &str,
    to: &str,
    date: &str,
) -> Result<Option<i64>, DbError> {
    if from == to {
        return Ok(Some(amount));
    }
    let (Some(a), Some(b)) = (get(db, from).await?, get(db, to).await?) else {
        return Ok(None);
    };
    let (ra, rb) = (rate_on(db, &a, date).await?, rate_on(db, &b, date).await?);
    let digits = |c: &Currency| u32::try_from(c.digits).unwrap_or(2);
    Ok(convert_minor(amount, digits(&a), ra, digits(&b), rb))
}

/// A price in the currency format (`CCurrencyLang::CurrencyFormat`). An unknown
/// currency gives an empty string.
pub async fn format_price(db: &Db, amount: i64, code: &str) -> Result<String, DbError> {
    let Some(c) = get(db, code).await? else {
        return Ok(String::new());
    };
    let digits = u32::try_from(c.digits).unwrap_or(2);
    Ok(format::price(amount, digits, &c.format()))
}

/// Rate date from the API: `YYYY-MM-DD` or `DD.MM.YYYY`. Empty, invalid or
/// with a year outside 1971–2037 means today.
pub async fn rate_date(db: &Db, raw: &str) -> Result<String, DbError> {
    let raw = raw.trim();
    let iso = match raw.split('.').collect::<Vec<_>>().as_slice() {
        [d, m, y] if raw.len() == 10 => format!("{y}-{m}-{d}"),
        _ => raw.get(..10).unwrap_or(raw).to_owned(),
    };
    let checked: Option<String> =
        sqlx::query_scalar("SELECT date(?1) WHERE date(?1) IS ?1 AND ?1 BETWEEN '1971' AND '2038'")
            .bind(&iso)
            .fetch_optional(db.read())
            .await?;
    match checked {
        Some(date) => Ok(date),
        None => Ok(sqlx::query_scalar("SELECT date('now', ?1)")
            .bind(db.now_modifier())
            .fetch_one(db.read())
            .await?),
    }
}

async fn pair(db: &Db, from: &str, to: &str, date: &str) -> Result<Option<(Rate, Rate)>, DbError> {
    let (Some(a), Some(b)) = (get(db, from).await?, get(db, to).await?) else {
        return Ok(None);
    };
    Ok(Some((
        rate_on(db, &a, date).await?,
        rate_on(db, &b, date).await?,
    )))
}

/// An amount from `from` into `to` with 1/10⁴ precision (`CCurrencyRates::ConvertCurrency`).
pub async fn convert_fixed(
    db: &Db,
    amount: Fixed,
    from: &str,
    to: &str,
    date: &str,
) -> Result<Option<Fixed>, DbError> {
    if from == to {
        return Ok(Some(amount));
    }
    let Some((a, b)) = pair(db, from, to, date).await? else {
        return Ok(None);
    };
    Ok(convert_minor(amount.0, 4, a, 4, b).map(Fixed))
}

/// Conversion factor as a decimal string up to 10 digits
/// (`CCurrencyRates::GetConvertFactorEx`).
pub async fn factor(db: &Db, from: &str, to: &str, date: &str) -> Result<Option<String>, DbError> {
    if from == to {
        return Ok(Some("1".to_owned()));
    }
    let Some((a, b)) = pair(db, from, to, date).await? else {
        return Ok(None);
    };
    const DIGITS: usize = 10;
    Ok(convert_minor(1, 0, a, DIGITS as u32, b).map(|v| {
        let s = format!("{:0>width$}", v, width = DIGITS + 1);
        let (int, frac) = s.split_at(s.len() - DIGITS);
        let frac = frac.trim_end_matches('0');
        if frac.is_empty() {
            int.to_owned()
        } else {
            format!("{int}.{frac}")
        }
    }))
}

/// An amount with 1/10⁴ precision in the currency format; an unknown currency gives an empty string.
pub async fn format_fixed(db: &Db, amount: Fixed, code: &str) -> Result<String, DbError> {
    let Some(c) = get(db, code).await? else {
        return Ok(String::new());
    };
    Ok(format::price(amount.0, 4, &c.format()))
}

/// Adds a currency without a rate (`CCurrency::Add`): `false` if the code is invalid
/// or already exists. The rate is set later through [`add_rate`].
pub async fn add(db: &Db, code: &str, digits: u32) -> Result<bool, DbError> {
    if !valid_code(code) || digits > 6 {
        return Ok(false);
    }
    let done = sqlx::query(
        "INSERT OR IGNORE INTO catalog_currencies (code, digits, rate_e4) VALUES (?1, ?2, 0)",
    )
    .bind(code)
    .bind(i64::from(digits))
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() > 0)
}
