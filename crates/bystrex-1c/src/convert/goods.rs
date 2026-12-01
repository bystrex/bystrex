//! Goods, offers, prices and stock.

use bystrex_core::migrate::{ElementRecord, Record};
use bystrex_core::migrate_catalog::{OfferRecord, PriceRecord, StockRecord};
use bystrex_core::money::Fixed;
use bystrex_core::schema::{IblockHeader, IblockKind, PropertyType};
use serde_json::{Map, Value};

use super::classifier::{property_record, service_props, SKU_PROPS};
use super::codes::{exchange_code, safe_path};
use super::{Converter, FileRef, Mode, PropState};
use crate::cml::{Offer, Pair, Product, PropValue};

fn pairs(list: &[Pair]) -> Option<Value> {
    let values: Vec<Value> = list
        .iter()
        .filter(|p| !p.value.is_empty())
        .map(|p| Value::String(format!("{}: {}", p.name, p.value)))
        .collect();
    (!values.is_empty()).then_some(Value::Array(values))
}

fn put(props: &mut Map<String, Value>, code: &str, value: &str) {
    if !value.is_empty() {
        props.insert(code.to_owned(), Value::String(value.to_owned()));
    }
}

fn is_true(v: &str) -> bool {
    matches!(v.trim().to_lowercase().as_str(), "true" | "да" | "1" | "y")
}

/// Integer part of a quantity for price tiers.
fn whole(q: Option<Fixed>) -> Option<i64> {
    q.map(|q| q.0 / Fixed::ONE.0)
}

impl Converter {
    /// Classifier property values; for a directory, `ИдЗначения` → value.
    fn prop_values(
        &mut self,
        list: Vec<PropValue>,
        props: &mut Map<String, Value>,
        element: &mut ElementRecord,
    ) {
        for pv in list {
            let first = pv.values.first().cloned().unwrap_or_default();
            match pv.id.as_str() {
                "CML2_ACTIVE" => element.active = is_true(&first) && element.active,
                "CML2_CODE" if bystrex_core::schema::is_code(&first) => element.code = first,
                "CML2_SORT" => element.sort = first.trim().parse().unwrap_or(element.sort),
                "CML2_ACTIVE_FROM" if !first.is_empty() => element.active_from = Some(first),
                "CML2_ACTIVE_TO" if !first.is_empty() => element.active_to = Some(first),
                "CML2_PREVIEW_TEXT" if !first.is_empty() => element.preview_text = Some(first),
                "CML2_DETAIL_TEXT" if !first.is_empty() => element.detail_text = Some(first),
                id if super::classifier::FIELD_IDS.contains(&id) => {}
                _ => {
                    let Some(prop) = self
                        .catalog()
                        .and_then(|(_, c)| c.props.get(&pv.id))
                        .cloned()
                    else {
                        continue;
                    };
                    let values: Vec<Value> = pv
                        .values
                        .iter()
                        .filter_map(|v| self.prop_value(&prop, v))
                        .collect();
                    let value = if prop.multiple {
                        (!values.is_empty()).then_some(Value::Array(values))
                    } else {
                        values.into_iter().next()
                    };
                    if let Some(value) = value {
                        props.insert(prop.code.clone(), value);
                    }
                }
            }
        }
    }

    fn prop_value(&mut self, prop: &PropState, raw: &str) -> Option<Value> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        match prop.kind {
            // Option not found: the value is empty; a product never creates new options.
            PropertyType::Enum => prop
                .values
                .iter()
                .find(|(id, _)| id == raw)
                .map(|(_, v)| Value::String(v.clone())),
            PropertyType::Number => {
                match Fixed::parse(raw).and_then(|n| serde_json::from_str(&n.to_string()).ok()) {
                    Some(n) => Some(n),
                    None => {
                        self.warnings
                            .push(format!("property {}: \"{raw}\" is not a number", prop.code));
                        None
                    }
                }
            }
            _ => Some(Value::String(raw.to_owned())),
        }
    }

    fn paths(&mut self, owner: &str, list: Vec<String>) -> Vec<String> {
        let mut ok = Vec::new();
        for raw in list {
            match safe_path(&raw) {
                Some(p) => ok.push(p),
                None => self.warnings.push(format!(
                    "product {owner}: path \"{raw}\" outside the exchange folder skipped"
                )),
            }
        }
        ok
    }

    pub(super) fn product(&mut self, p: Product, out: &mut Vec<Record>) {
        let Some((_, catalog)) = self.catalog() else {
            return;
        };
        let iblock = catalog.code.clone();
        let mut groups = p.groups.into_iter();
        let mut element = ElementRecord {
            iblock: iblock.clone(),
            section_xml_id: groups.next(),
            extra_section_xml_ids: groups.collect(),
            name: p.name,
            sort: 500,
            active: !p.deleted,
            ..ElementRecord::default()
        };
        if !p.full_name.is_empty() {
            element.preview_text = Some(p.full_name);
            element.preview_text_type = Some("text".into());
        }
        let mut html = p.description.contains('<') && p.description.contains('>');
        let mut requisites = Vec::new();
        for r in p.requisites {
            if r.name == "ОписаниеВФорматеHTML" {
                if is_true(&r.value) {
                    html = true;
                } else if r.value.contains('<') {
                    element.detail_text = Some(r.value);
                    html = true;
                }
            } else {
                requisites.push(r);
            }
        }
        if element.detail_text.is_none() && !p.description.is_empty() {
            element.detail_text = Some(p.description);
        }
        if element.detail_text.is_some() {
            element.detail_text_type = Some(if html { "html" } else { "text" }.into());
        }
        let mut props = Map::new();
        put(&mut props, "CML2_ARTICLE", &p.article);
        put(&mut props, "CML2_BAR_CODE", &p.barcode);
        put(&mut props, "CML2_MANUFACTURER", &p.manufacturer);
        if let Some(unit) = &p.unit {
            put(
                &mut props,
                "CML2_BASE_UNIT",
                if unit.name.is_empty() {
                    &unit.code
                } else {
                    &unit.name
                },
            );
        }
        if let Some(v) = pairs(&requisites) {
            props.insert("CML2_TRAITS".into(), v);
        }
        if let Some(v) = pairs(&p.taxes) {
            props.insert("CML2_TAXES".into(), v);
        }
        element.code = exchange_code(&element.name, &p.id);
        self.prop_values(p.props, &mut props, &mut element);

        element.props = props;
        let pictures = self.paths(&p.id, p.pictures);
        let files = self.paths(&p.id, p.files);
        if !pictures.is_empty() || !files.is_empty() {
            self.files.push(FileRef {
                iblock,
                xml_id: p.id.clone(),
                pictures,
                files,
            });
        }
        element.xml_id = p.id;
        out.push(Record::Element(element));
    }

    /// The offers infoblock and its service properties: once per file,
    /// at the first characteristic offer.
    fn ensure_sku(&mut self, out: &mut Vec<Record>) -> Option<(String, String)> {
        let (id, catalog) = self.catalog()?;
        let (code, sku, name) = (
            catalog.code.clone(),
            catalog.offers_code(),
            catalog.name.clone(),
        );
        let id = id.clone();
        if let Mode::Offers {
            sku_ready: ready @ false,
            ..
        } = &mut self.mode
        {
            *ready = true;
            out.push(Record::Iblock(IblockHeader {
                code: sku.clone(),
                name: format!("Offers ({name})"),
                xml_id: Some(format!("{id}#")),
                kind: IblockKind::Catalog,
                ..IblockHeader::default()
            }));
            service_props(&sku, SKU_PROPS, out);
        }
        Some((code, sku))
    }

    pub(super) fn offer(&mut self, o: Offer, out: &mut Vec<Record>) {
        let target = if o.variant.is_some() {
            let Some((product_iblock, sku)) = self.ensure_sku(out) else {
                return;
            };
            if !o.name.is_empty() {
                self.sku_offer(&o, &product_iblock, &sku, out);
            }
            sku
        } else {
            match self.catalog() {
                Some((_, c)) => c.code.clone(),
                None => return,
            }
        };
        for price in o.prices {
            let fallback = self
                .state
                .price_types
                .get(&price.type_id)
                .cloned()
                .unwrap_or_else(|| "RUB".into());
            let currency = self.currency(&price.currency, &fallback);
            out.push(Record::Price(PriceRecord {
                iblock: target.clone(),
                xml_id: o.id.clone(),
                price_type: price.type_id,
                amount: price.amount.to_string(),
                currency,
                quantity_from: whole(price.quantity_from),
                quantity_to: whole(price.quantity_to),
            }));
        }
        let stock = |store: Option<String>, q: Fixed| {
            Record::Stock(StockRecord {
                iblock: target.clone(),
                xml_id: o.id.clone(),
                store,
                quantity: q.to_string(),
            })
        };
        // With warehouses, the total stock is the sum over warehouses.
        let total = if o.stores.is_empty() {
            o.quantity
        } else {
            o.stores.iter().try_fold(Fixed(0), |sum, s| {
                sum.0.checked_add(s.quantity.0).map(Fixed)
            })
        };
        for s in &o.stores {
            out.push(stock(Some(s.store_id.clone()), s.quantity));
        }
        if let Some(total) = total {
            out.push(stock(None, total));
        }
    }

    fn sku_offer(&mut self, o: &Offer, product_iblock: &str, sku: &str, out: &mut Vec<Record>) {
        let mut element = ElementRecord {
            iblock: sku.to_owned(),
            xml_id: o.id.clone(),
            name: o.name.clone(),
            sort: 500,
            active: !o.deleted,
            ..ElementRecord::default()
        };
        let mut props = Map::new();
        put(&mut props, "CML2_ARTICLE", &o.article);
        put(&mut props, "CML2_BAR_CODE", &o.barcode);
        if let Some(v) = pairs(&o.features) {
            props.insert("CML2_ATTRIBUTES".into(), v);
        }
        // Classifier properties seen on offers also get
        // a schema in the offers infoblock.
        for pv in &o.props {
            let Some(prop) = self
                .catalog()
                .and_then(|(_, c)| c.props.get(&pv.id))
                .cloned()
            else {
                continue;
            };
            if !self.sku_props.contains(&prop.code) {
                self.sku_props.push(prop.code.clone());
                out.push(property_record(sku, &prop));
            }
        }
        element.code = exchange_code(&o.name, &o.id);
        self.prop_values(o.props.clone(), &mut props, &mut element);

        element.props = props;
        out.push(Record::Offer(Box::new(OfferRecord {
            product_iblock: product_iblock.to_owned(),
            product_xml_id: o.product_id.clone(),
            element,
        })));
    }
}
