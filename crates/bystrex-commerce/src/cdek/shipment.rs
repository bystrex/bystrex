//! Registering a parcel with СДЭК and reading its status.

use serde::Serialize;
use serde_json::{json, Value};

use super::{valid_code, Cdek, CdekError, Package};

/// Where a parcel starts: a СДЭК office or the shop's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Point(String),
    Address { postal: String, address: String },
}

/// Where a parcel goes: a pickup point or the recipient's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Point(String),
    Address { postal: String, address: String },
}

/// A row of the parcel: cost per unit in minor units of roubles, weight per unit in grams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipmentItem {
    pub name: String,
    pub ware_key: String,
    pub amount: u32,
    pub weight: u32,
    pub cost: i64,
}

/// A parcel to register: the shop's order number, the tariff and the route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shipment {
    pub number: String,
    pub tariff: u32,
    pub from: Origin,
    pub to: Destination,
    pub recipient_name: String,
    pub recipient_phone: String,
    pub package: Package,
    pub items: Vec<ShipmentItem>,
}

/// What СДЭК knows about a registered order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tracking {
    /// The СДЭК waybill number, once assigned.
    pub number: Option<String>,
    /// The latest status code, `CREATED`, `DELIVERED` and the like.
    pub status: Option<String>,
}

fn valid_uuid(u: &str) -> bool {
    u.len() == 36 && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Minor units of roubles as a JSON number `123.45`, built from text.
fn money_number(minor: i64) -> Value {
    let sign = if minor < 0 { "-" } else { "" };
    let m = minor.unsigned_abs();
    serde_json::from_str(&format!("{sign}{}.{:02}", m / 100, m % 100)).unwrap_or(Value::Null)
}

impl Cdek {
    /// Registers a parcel with СДЭК (`POST /orders`); returns the СДЭК order
    /// uuid. The recipient's name and phone go to СДЭК: the courier needs them.
    pub async fn create_order(&self, s: &Shipment) -> Result<String, CdekError> {
        if s.recipient_name.trim().is_empty() || s.recipient_phone.trim().is_empty() {
            return Err(CdekError::Invalid(
                "the recipient needs a name and a phone".into(),
            ));
        }
        let mut body = json!({
            "type": 1,
            "number": s.number,
            "tariff_code": s.tariff,
            "recipient": {"name": s.recipient_name, "phones": [{"number": s.recipient_phone}]},
            "packages": [{
                "number": s.number,
                "weight": s.package.weight, "length": s.package.length,
                "width": s.package.width, "height": s.package.height,
                "items": s.items.iter().map(|i| json!({
                    "name": i.name, "ware_key": i.ware_key, "amount": i.amount,
                    "weight": i.weight, "cost": money_number(i.cost),
                    "payment": {"value": 0},
                })).collect::<Vec<_>>(),
            }],
        });
        match &s.from {
            Origin::Point(code) => body["shipment_point"] = json!(code),
            Origin::Address { postal, address } => {
                body["from_location"] = json!({"postal_code": postal, "address": address});
            }
        }
        match &s.to {
            Destination::Point(code) => body["delivery_point"] = json!(code),
            Destination::Address { postal, address } => {
                body["to_location"] = json!({"postal_code": postal, "address": address});
            }
        }
        let answer = self
            .call(self.client.post(format!("{}/orders", self.api)).json(&body))
            .await?;
        if let Some(error) = answer["requests"][0]["errors"]
            .as_array()
            .and_then(|e| e.first())
        {
            let message = error["message"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect();
            return Err(CdekError::Refused {
                status: 200,
                message,
            });
        }
        answer["entity"]["uuid"]
            .as_str()
            .filter(|u| valid_uuid(u))
            .map(str::to_owned)
            .ok_or(CdekError::Malformed("no order uuid"))
    }

    /// The СДЭК number (tracking) and the latest status code of an order.
    pub async fn order_status(&self, uuid: &str) -> Result<Tracking, CdekError> {
        if !valid_uuid(uuid) {
            return Err(CdekError::Invalid("not an order uuid".into()));
        }
        let answer = self
            .call(self.client.get(format!("{}/orders/{uuid}", self.api)))
            .await?;
        let entity = &answer["entity"];
        let number = entity["cdek_number"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| entity["cdek_number"].as_u64().map(|n| n.to_string()))
            .filter(|n| valid_code(n));
        // СДЭК lists statuses newest first.
        let status = entity["statuses"][0]["code"]
            .as_str()
            .filter(|c| valid_code(c))
            .map(str::to_owned);
        Ok(Tracking { number, status })
    }
}
