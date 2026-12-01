//! Classifier: infoblock, service properties, properties, groups, price types.

use bystrex_core::migrate::{PropertyRecord, Record, SectionRecord};
use bystrex_core::migrate_catalog::PriceTypeRecord;
use bystrex_core::money::currency;
use bystrex_core::schema::{IblockHeader, IblockKind, PropertySchema, PropertyType};

use super::codes::{exchange_code, property_code};
use super::{CatalogState, Converter, PropState};
use crate::cml::{Group, Header, PriceType, Property};
use crate::Error;

/// Property `Ид`s that mean an element field rather than a property.
pub(super) const FIELD_IDS: &[&str] = &[
    "CML2_ACTIVE",
    "CML2_CODE",
    "CML2_SORT",
    "CML2_ACTIVE_FROM",
    "CML2_ACTIVE_TO",
    "CML2_PREVIEW_TEXT",
    "CML2_DETAIL_TEXT",
    "CML2_PREVIEW_PICTURE",
];

/// Service properties of the goods infoblock: code, name, type, multiple.
const CATALOG_PROPS: &[(&str, &str, PropertyType, bool)] = &[
    ("CML2_ARTICLE", "Артикул", PropertyType::String, false),
    ("CML2_BAR_CODE", "Штрихкод", PropertyType::String, false),
    (
        "CML2_ATTRIBUTES",
        "Характеристики",
        PropertyType::String,
        true,
    ),
    ("CML2_TRAITS", "Реквизиты", PropertyType::String, true),
    (
        "CML2_BASE_UNIT",
        "Базовая единица",
        PropertyType::String,
        false,
    ),
    ("CML2_TAXES", "Ставки налогов", PropertyType::String, true),
    (
        "CML2_MANUFACTURER",
        "Производитель",
        PropertyType::String,
        false,
    ),
    ("MORE_PHOTO", "Картинки", PropertyType::File, true),
    ("FILES", "Файлы", PropertyType::File, true),
];

/// Service properties of the offers infoblock.
pub(super) const SKU_PROPS: &[(&str, &str, PropertyType, bool)] = &[
    ("CML2_ARTICLE", "Артикул", PropertyType::String, false),
    ("CML2_BAR_CODE", "Штрихкод", PropertyType::String, false),
    (
        "CML2_ATTRIBUTES",
        "Характеристики",
        PropertyType::String,
        true,
    ),
];

pub(super) fn service_props(
    iblock: &str,
    list: &[(&str, &str, PropertyType, bool)],
    out: &mut Vec<Record>,
) {
    for &(code, name, kind, multiple) in list {
        out.push(Record::Property(PropertyRecord {
            iblock: iblock.to_owned(),
            property: PropertySchema {
                code: code.to_owned(),
                name: name.to_owned(),
                kind,
                multiple,
                ..PropertySchema::default()
            },
        }));
    }
}

pub(super) fn property_record(iblock: &str, p: &PropState) -> Record {
    Record::Property(PropertyRecord {
        iblock: iblock.to_owned(),
        property: PropertySchema {
            code: p.code.clone(),
            name: p.name.clone(),
            kind: p.kind,
            multiple: p.multiple,
            values: p.values.iter().map(|(_, v)| v.clone()).collect(),
            value_xml_ids: p
                .values
                .iter()
                .map(|(id, v)| (v.clone(), id.clone()))
                .collect(),
            ..PropertySchema::default()
        },
    })
}

impl Converter {
    /// Codes already taken on the site by infoblocks not from 1C: the catalog will not get them.
    pub fn reserve(&mut self, codes: impl IntoIterator<Item = String>) {
        self.reserved.extend(codes);
    }

    pub(super) fn open_catalog(&mut self, h: &Header, out: &mut Vec<Record>) {
        if !h.classifier_id.is_empty() {
            self.state
                .classifiers
                .insert(h.classifier_id.clone(), h.id.clone());
        }
        if let super::Mode::Classifier(cls) = &self.mode {
            self.state.classifiers.insert(cls.clone(), h.id.clone());
        }
        if !self.state.catalogs.contains_key(&h.id) {
            let base = exchange_code(&h.name, "catalog");
            let taken = |code: &str| {
                self.reserved.contains(code)
                    || self.reserved.contains(&format!("{code}_offers"))
                    || self.state.catalogs.values().any(|c| c.code == code)
            };
            let code = if taken(&base) {
                (1u32..)
                    .map(|n| format!("{base}_{n}"))
                    .find(|c| !taken(c))
                    .unwrap_or(base)
            } else {
                base
            };
            self.state.catalogs.insert(
                h.id.clone(),
                CatalogState {
                    code,
                    ..CatalogState::default()
                },
            );
        }
        let Some(catalog) = self.state.catalogs.get_mut(&h.id) else {
            return;
        };
        if !h.name.is_empty() {
            catalog.name = h.name.clone();
        }
        out.push(Record::Iblock(IblockHeader {
            code: catalog.code.clone(),
            name: catalog.name.clone(),
            xml_id: Some(h.id.clone()),
            kind: IblockKind::Catalog,
            ..IblockHeader::default()
        }));
        service_props(&catalog.code, CATALOG_PROPS, out);
    }

    pub(super) fn group(&mut self, g: Group, out: &mut Vec<Record>) {
        let Some((_, catalog)) = self.catalog() else {
            return;
        };
        let iblock = catalog.code.clone();
        self.section_sort += 10;
        // The database picks a free code on write, so it does not depend on group order.
        let code = exchange_code(&g.name, &g.id);
        self.groups.push(g.id.clone());
        out.push(Record::Section(SectionRecord {
            iblock,
            xml_id: g.id,
            parent_xml_id: g.parent,
            code,
            name: g.name,
            sort: self.section_sort,
            active: !g.deleted,
            description: (!g.description.is_empty()).then_some(g.description),
            ..SectionRecord::default()
        }));
    }

    pub(super) fn property(&mut self, p: Property, out: &mut Vec<Record>) {
        if FIELD_IDS.contains(&p.id.as_str()) {
            return;
        }
        let kind = match p.kind.as_str() {
            "Справочник" => PropertyType::Enum,
            "Число" => PropertyType::Number,
            "Дата" | "ДатаВремя" => PropertyType::Date,
            _ => PropertyType::String,
        };
        if kind == PropertyType::Enum && p.values.is_empty() {
            self.warnings.push(format!(
                "reference property \"{}\" without options skipped",
                p.name
            ));
            return;
        }
        let only_changes = self.only_changes_now();
        let Some(id) = self.catalog().map(|(id, _)| id.clone()) else {
            return;
        };
        let Some(catalog) = self.state.catalogs.get_mut(&id) else {
            return;
        };
        let code = match catalog.props.get(&p.id) {
            Some(known) => known.code.clone(),
            None => property_code(&p.name, |c| {
                CATALOG_PROPS.iter().any(|s| s.0 == c)
                    || catalog.props.values().any(|q| q.code == c)
            }),
        };
        let mut values = match catalog.props.remove(&p.id) {
            Some(old) if only_changes => old.values,
            _ => Vec::new(),
        };
        for (vid, value) in p.values {
            match values.iter_mut().find(|(id, _)| *id == vid) {
                Some(slot) => slot.1 = value,
                None => values.push((vid, value)),
            }
        }
        let prop = PropState {
            code,
            name: p.name,
            kind,
            multiple: p.multiple,
            values,
        };
        out.push(property_record(&catalog.code, &prop));
        catalog.props.insert(p.id, prop);
    }

    /// Price type. Two types with the same `Ид` are rejected: prices of one type
    /// would land under another, and the product would sell at the wrong price.
    pub(super) fn price_type(&mut self, t: PriceType, out: &mut Vec<Record>) -> Result<(), Error> {
        if !self.price_type_ids.insert(t.id.clone()) {
            return Err(Error::Fatal(
                crate::exchange::text::SAME_PRICE_TYPES.to_owned(),
            ));
        }
        let iso = self.currency(&t.currency, "RUB");
        self.state.price_types.insert(t.id.clone(), iso);
        self.price_type_sort += 100;
        out.push(Record::PriceType(PriceTypeRecord {
            xml_id: t.id,
            name: t.name,
            code: String::new(),
            base: false,
            sort: self.price_type_sort,
        }));
        Ok(())
    }

    /// Currency from the file: `руб` → `RUB`; non-Latin → `RUB` with a warning.
    pub(super) fn currency(&mut self, raw: &str, fallback: &str) -> String {
        if raw.trim().is_empty() {
            return fallback.to_owned();
        }
        currency::iso(raw).unwrap_or_else(|| {
            self.warnings.push(format!(
                "currency \"{raw}\" is not in ASCII letters: price imported in RUB"
            ));
            "RUB".to_owned()
        })
    }
}
