//! ЮKassa, API v3: a payment with redirect confirmation and a 54-FZ receipt.
//! Basic authentication by shop id and secret key; every POST carries an
//! `Idempotence-Key`. Notifications are not signed, so the shop checks every
//! one by asking for the payment again.

use std::time::Duration;

use bystrex_core::money::Fixed;
use serde_json::{json, Value};

use crate::payment::{valid_id, NewPayment, Payment, PaymentError, PaymentProvider, PaymentStatus};
use crate::receipt::amount_text;

pub const API: &str = "https://api.yookassa.ru/v3";
const TIMEOUT: Duration = Duration::from_secs(20);
/// ЮKassa limits a payment description to 128 characters.
const MAX_DESCRIPTION: usize = 128;

#[derive(Debug, Clone)]
pub struct YooKassa {
    shop_id: String,
    secret: String,
    api: String,
    client: reqwest::Client,
}

impl YooKassa {
    pub fn new(shop_id: &str, secret: &str) -> Result<Self, PaymentError> {
        Self::with_api(shop_id, secret, API)
    }

    /// A client of another API address: a test server.
    pub fn with_api(shop_id: &str, secret: &str, api: &str) -> Result<Self, PaymentError> {
        if shop_id.is_empty() || secret.is_empty() {
            return Err(PaymentError::Invalid(
                "ЮKassa needs a shop id and a secret key".into(),
            ));
        }
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            shop_id: shop_id.to_owned(),
            secret: secret.to_owned(),
            api: api.trim_end_matches('/').to_owned(),
            client,
        })
    }

    async fn answer(response: reqwest::Response) -> Result<Payment, PaymentError> {
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let message = body["description"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect();
            return Err(PaymentError::Refused {
                status: status.as_u16(),
                message,
            });
        }
        parse(&body)
    }
}

/// The request body of a new payment.
pub fn body(p: &NewPayment) -> Result<Value, PaymentError> {
    if p.amount <= 0 {
        return Err(PaymentError::Invalid(
            "the payment amount must be positive".into(),
        ));
    }
    let mut body = json!({
        "amount": {"value": amount_text(p.amount, &p.currency), "currency": p.currency},
        "capture": true,
        "confirmation": {"type": "redirect", "return_url": p.return_url},
        "description": p.description.chars().filter(|c| !c.is_control()).take(MAX_DESCRIPTION).collect::<String>(),
        "metadata": {"order_id": p.order_id.to_string()},
    });
    if let Some(receipt) = &p.receipt {
        receipt.check(p.amount).map_err(PaymentError::Invalid)?;
        body["receipt"] = receipt.to_json(&p.currency);
    }
    Ok(body)
}

fn minor(value: &str, iso: &str) -> Option<i64> {
    Fixed::parse(value)?.to_minor(bystrex_core::money::currency::minor_digits(iso))
}

/// A payment object of the API.
pub fn parse(v: &Value) -> Result<Payment, PaymentError> {
    let bad = |what: &str| PaymentError::Malformed(what.to_owned());
    let id = v["id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(|| bad("id"))?;
    let status = v["status"]
        .as_str()
        .and_then(PaymentStatus::parse)
        .ok_or_else(|| bad("status"))?;
    let currency = v["amount"]["currency"]
        .as_str()
        .filter(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase()))
        .ok_or_else(|| bad("currency"))?;
    let amount = v["amount"]["value"]
        .as_str()
        .and_then(|a| minor(a, currency))
        .ok_or_else(|| bad("amount"))?;
    let confirmation_url = v["confirmation"]["confirmation_url"]
        .as_str()
        .map(str::to_owned);
    if confirmation_url
        .as_ref()
        .is_some_and(|u| !u.starts_with("https://"))
    {
        return Err(bad("confirmation_url"));
    }
    Ok(Payment {
        id: id.to_owned(),
        status,
        paid: v["paid"].as_bool().unwrap_or(false),
        amount,
        currency: currency.to_owned(),
        confirmation_url,
        order_id: v["metadata"]["order_id"]
            .as_str()
            .and_then(|o| o.parse().ok()),
        test: v["test"].as_bool().unwrap_or(false),
    })
}

impl PaymentProvider for YooKassa {
    async fn create(&self, p: &NewPayment) -> Result<Payment, PaymentError> {
        let body = body(p)?;
        let response = self
            .client
            .post(format!("{}/payments", self.api))
            .basic_auth(&self.shop_id, Some(&self.secret))
            .header("Idempotence-Key", &p.idempotence_key)
            .json(&body)
            .send()
            .await?;
        Self::answer(response).await
    }

    async fn fetch(&self, id: &str) -> Result<Payment, PaymentError> {
        if !valid_id(id) {
            return Err(PaymentError::Invalid("bad payment id".into()));
        }
        let response = self
            .client
            .get(format!("{}/payments/{id}", self.api))
            .basic_auth(&self.shop_id, Some(&self.secret))
            .send()
            .await?;
        Self::answer(response).await
    }
}
