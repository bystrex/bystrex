//! "Catalog" module records in the import format: price types, warehouses, offers,
//! prices and stock. Both migration from Bitrix and the 1C exchange write them.

use serde::{Deserialize, Serialize};

use crate::migrate::ElementRecord;

fn default_sort() -> i64 {
    100
}

fn default_true() -> bool {
    true
}

/// Price type (`price_type`): "Retail", "Wholesale".
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PriceTypeRecord {
    pub xml_id: String,
    pub name: String,
    /// Symbolic code: `BASE`, `RETAIL`.
    #[serde(default)]
    pub code: String,
    /// The catalog's base price type.
    #[serde(default)]
    pub base: bool,
    #[serde(default = "default_sort")]
    pub sort: i64,
}

/// Warehouse (`store`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StoreRecord {
    pub xml_id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default = "default_sort")]
    pub sort: i64,
}

/// An offer (`offer`): an element of the offers infoblock linked
/// to product `product_xml_id` from infoblock `product_iblock`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct OfferRecord {
    pub product_iblock: String,
    pub product_xml_id: String,
    #[serde(flatten)]
    pub element: ElementRecord,
}

/// Price of a product or offer (`price`).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PriceRecord {
    /// Infoblock and `xml_id` of the product or offer.
    pub iblock: String,
    pub xml_id: String,
    /// `xml_id` of the price type.
    pub price_type: String,
    /// A decimal string: `"4990.50"`. JSON numbers are not accepted: they
    /// lack the precision for money.
    pub amount: String,
    /// ISO 4217 code: `RUB`.
    pub currency: String,
    /// Quantity range "from" and "to" inclusive; without them, the price is for any quantity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity_from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity_to: Option<i64>,
}

/// Stock of a product or offer (`stock`): at warehouse `store` or overall.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StockRecord {
    pub iblock: String,
    pub xml_id: String,
    /// Warehouse `xml_id`; without it, the overall available stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    /// A decimal string: `"12"`, `"0.5"`.
    pub quantity: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_flattens_element_fields() {
        let v = serde_json::json!({
            "product_iblock": "catalog", "product_xml_id": "t-1",
            "iblock": "catalog_offers", "xml_id": "t-1#c", "code": "", "name": "Blue"
        });
        let offer: OfferRecord = serde_json::from_value(v).unwrap();
        assert_eq!(offer.element.iblock, "catalog_offers");
        assert_eq!(offer.product_xml_id, "t-1");
    }

    #[test]
    fn price_amount_must_be_a_string() {
        let ok = serde_json::json!({"iblock": "c", "xml_id": "t", "price_type": "p", "amount": "1.5", "currency": "RUB"});
        assert!(serde_json::from_value::<PriceRecord>(ok).is_ok());
        let float = serde_json::json!({"iblock": "c", "xml_id": "t", "price_type": "p", "amount": 1.5, "currency": "RUB"});
        assert!(serde_json::from_value::<PriceRecord>(float).is_err());
    }
}
