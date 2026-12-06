//! A 54-FZ receipt sent with a payment: who gets it and what was sold, with
//! the VAT rate, the subject and mode of payment and the marking code of each
//! row. The provider's online cash register prints it.
//!
//! The buyer's e-mail or phone goes to the provider only inside a receipt: the
//! law requires it there, and the site owner turns receipts on.

use base64::Engine;
use bystrex_core::money::{currency, Fixed};
use serde_json::{json, Value};

/// The longest row name a receipt takes.
pub const MAX_DESCRIPTION: usize = 128;
/// Rows in one receipt at most.
pub const MAX_ITEMS: usize = 100;

/// Where the receipt goes: e-mail or phone, at least one.
#[derive(Debug, Clone, Default)]
pub struct Customer {
    pub email: Option<String>,
    pub phone: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReceiptItem {
    pub description: String,
    pub quantity: Fixed,
    /// Price of one unit after discounts, minor units.
    pub price: i64,
    /// VAT code of the provider: 1 — no VAT, 2 — 0%, 3 — 10%, 4 — 20% and so on.
    pub vat_code: u8,
    /// `commodity`, `service`, `payment`...
    pub subject: String,
    /// `full_payment`, `full_prepayment`...
    pub mode: String,
    /// The marking code as scanned (GS1 DataMatrix), for marked goods.
    pub mark_code: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Receipt {
    pub customer: Customer,
    pub items: Vec<ReceiptItem>,
}

/// `4990.00` for 499000 kopecks: an amount the way providers take it.
pub fn amount_text(minor: i64, iso: &str) -> String {
    let digits = currency::minor_digits(iso);
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    if digits == 0 {
        return format!("{sign}{abs}");
    }
    let div = 10_u64.pow(digits);
    format!(
        "{sign}{}.{:0width$}",
        abs / div,
        abs % div,
        width = digits as usize
    )
}

/// `2.000`: three places, as receipts show quantities.
fn quantity_text(q: Fixed) -> String {
    let v = q.0;
    format!("{}.{:03}", v / 10_000, (v % 10_000) / 10)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl Receipt {
    /// Checks the receipt against the payment amount; the error says why.
    pub fn check(&self, amount: i64) -> Result<(), String> {
        if self.customer.email.is_none() && self.customer.phone.is_none() {
            return Err("a receipt needs the buyer's e-mail or phone".into());
        }
        if self.items.is_empty() || self.items.len() > MAX_ITEMS {
            return Err(format!("a receipt takes 1 to {MAX_ITEMS} rows"));
        }
        let mut sum: i64 = 0;
        for item in &self.items {
            if item.quantity.0 <= 0 || item.price < 0 || !(1..=12).contains(&item.vat_code) {
                return Err(format!("bad receipt row \"{}\"", item.description));
            }
            let line = i128::from(item.price) * i128::from(item.quantity.0) / 10_000;
            sum = sum.saturating_add(i64::try_from(line).unwrap_or(i64::MAX));
        }
        if sum != amount {
            return Err(format!(
                "receipt rows sum to {sum}, the payment is {amount}"
            ));
        }
        Ok(())
    }

    /// The receipt in the provider's JSON.
    pub fn to_json(&self, iso: &str) -> Value {
        let mut customer = serde_json::Map::new();
        if let Some(email) = &self.customer.email {
            customer.insert("email".into(), email.clone().into());
        }
        if let Some(phone) = &self.customer.phone {
            let digits: String = phone.chars().filter(char::is_ascii_digit).collect();
            customer.insert("phone".into(), digits.into());
        }
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|i| {
                let mut row = json!({
                    "description": cut(&i.description, MAX_DESCRIPTION),
                    "quantity": quantity_text(i.quantity),
                    "amount": {"value": amount_text(i.price, iso), "currency": iso},
                    "vat_code": i.vat_code,
                    "payment_subject": i.subject,
                    "payment_mode": i.mode,
                });
                if let Some(code) = &i.mark_code {
                    let gs1 = base64::engine::general_purpose::STANDARD.encode(code.as_bytes());
                    row["mark_code_info"] = json!({ "gs_1m": gs1 });
                    row["mark_mode"] = "0".into();
                }
                row
            })
            .collect();
        json!({ "customer": customer, "items": items })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(price: i64, q: i64) -> ReceiptItem {
        ReceiptItem {
            description: "Drill\nX".into(),
            quantity: Fixed(q * 10_000),
            price,
            vat_code: 4,
            subject: "commodity".into(),
            mode: "full_payment".into(),
            mark_code: None,
        }
    }

    #[test]
    fn amounts_and_checks() {
        assert_eq!(amount_text(499_000, "RUB"), "4990.00");
        assert_eq!(amount_text(5, "RUB"), "0.05");
        assert_eq!(amount_text(1200, "JPY"), "1200");
        let r = Receipt {
            customer: Customer {
                email: Some("a@example.test".into()),
                phone: None,
            },
            items: vec![item(499_000, 2)],
        };
        assert!(r.check(998_000).is_ok());
        assert!(r.check(998_001).is_err());
        let json = r.to_json("RUB");
        assert_eq!(json["items"][0]["quantity"], "2.000");
        assert_eq!(json["items"][0]["description"], "DrillX");
        let none = Receipt {
            customer: Customer::default(),
            ..r
        };
        assert!(none.check(998_000).is_err());
    }
}
