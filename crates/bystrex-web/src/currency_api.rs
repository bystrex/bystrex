//! Currencies for site code: `CCurrency`, `CCurrencyRates`, `CCurrencyLang`.
//!
//! All calculations are in Rust in fixed point; JS gets a decimal
//! string. A missing rate or currency gives `"0"` on conversion and an empty string on
//! output, as in the previous system. The methods are available only if the
//! "Catalog" module is enabled.

use bystrex_core::money::Fixed;
use bystrex_db::catalog::currency;
use bystrex_db::Db;
use serde_json::{json, Value};

/// A string argument; a number from JS is accepted too.
fn text(args: &Value, key: &str) -> String {
    match &args[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A currency code: an invalid one becomes empty and is not found.
fn code(args: &Value, key: &str) -> String {
    let c = text(args, key).trim().to_ascii_uppercase();
    if currency::valid_code(&c) {
        c
    } else {
        String::new()
    }
}

pub(crate) async fn call(db: &Db, method: &str, args: &Value) -> Result<Value, String> {
    let err = |e: bystrex_db::DbError| format!("bystrex.{method}: {e}");
    match method {
        "currency.base" => Ok(json!(currency::base(db).await.map_err(err)?)),
        "currency.convert" | "currency.factor" => {
            let (from, to) = (code(args, "from"), code(args, "to"));
            let date = currency::rate_date(db, &text(args, "date"))
                .await
                .map_err(err)?;
            let out = if method == "currency.factor" {
                currency::factor(db, &from, &to, &date).await.map_err(err)?
            } else {
                let Some(amount) = Fixed::parse(&text(args, "amount")) else {
                    return Ok(json!("0"));
                };
                currency::convert_fixed(db, amount, &from, &to, &date)
                    .await
                    .map_err(err)?
                    .map(|v| v.to_string())
            };
            Ok(json!(out.unwrap_or_else(|| "0".to_owned())))
        }
        "currency.format" => {
            let Some(amount) = Fixed::parse(&text(args, "amount")) else {
                return Ok(json!(""));
            };
            let c = code(args, "code");
            if args["template"] == json!(false) {
                let Some(cur) = currency::get(db, &c).await.map_err(err)? else {
                    return Ok(json!(""));
                };
                let f = cur.format();
                return Ok(json!(bystrex_core::money::format::number(amount.0, 4, &f)));
            }
            Ok(json!(currency::format_fixed(db, amount, &c)
                .await
                .map_err(err)?))
        }
        _ => Err(format!("bystrex.{method}: the method is not supported yet")),
    }
}
