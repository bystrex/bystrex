#![allow(clippy::unwrap_used, clippy::expect_used)]
//! CommerceML from `fixtures/1c/` → import format records.

use std::path::PathBuf;

use bystrex_1c::convert::{Converter, Records, State};
use bystrex_1c::{Error, Parser};
use bystrex_core::migrate::{ElementRecord, Record};
use bystrex_core::schema::{IblockKind, PropertyType};
use serde_json::json;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/1c")
        .join(name)
}

fn convert(conv: &mut Converter, name: &str) -> Vec<Record> {
    let file = std::fs::File::open(fixture(name)).unwrap();
    Records::new(Parser::new(file).unwrap(), conv)
        .collect::<Result<_, _>>()
        .unwrap()
}

fn element<'a>(records: &'a [Record], xml_id: &str) -> &'a ElementRecord {
    records
        .iter()
        .find_map(|r| match r {
            Record::Element(e) if e.xml_id == xml_id => Some(e),
            Record::Offer(o) if o.element.xml_id == xml_id => Some(&o.element),
            _ => None,
        })
        .unwrap()
}

#[test]
fn catalog_file_becomes_iblock_sections_and_elements() {
    let mut conv = Converter::new(State::default());
    let records = convert(&mut conv, "cml2/import.xml");
    assert!(!conv.only_changes());

    let Record::Iblock(iblock) = &records[0] else {
        panic!("the infoblock record comes first: {:?}", records[0])
    };
    assert_eq!(iblock.code, "osnovnoy_katalog_tovarov");
    assert_eq!(iblock.xml_id.as_deref(), Some("cat-1"));
    assert_eq!(iblock.kind, IblockKind::Catalog);

    let sections: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Section(s) => Some((
                s.xml_id.as_str(),
                s.code.as_str(),
                s.sort,
                s.parent_xml_id.as_deref(),
                s.active,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        sections,
        [
            ("g-tools", "instrumenty", 110, None, true),
            ("g-drills", "dreli", 120, Some("g-tools"), true),
            ("g-saws", "pily_lobziki", 130, Some("g-tools"), true),
            ("g-paint", "kraski", 140, None, false),
        ]
    );

    let props: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Property(p)
                if !p.property.code.starts_with("CML2_")
                    && p.property.kind != PropertyType::File =>
            {
                Some((
                    p.property.code.as_str(),
                    p.property.kind,
                    p.property.multiple,
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        props,
        [
            ("BREND", PropertyType::Enum, false),
            ("MOSHCHNOST_VT", PropertyType::Number, false),
            ("TSVET", PropertyType::String, true)
        ]
    );

    let drill = element(&records, "t-drill-100");
    assert_eq!(drill.code, "drel_udarnaya_800_vt");
    assert_eq!(drill.section_xml_id.as_deref(), Some("g-drills"));
    assert_eq!(
        drill.preview_text.as_deref(),
        Some("Дрель ударная DR-100, 800 Вт")
    );
    assert_eq!(drill.props["BREND"], json!("Акме"));
    assert_eq!(drill.props["MOSHCHNOST_VT"], json!(800));
    assert_eq!(drill.props["TSVET"], json!(["синий", "чёрный"]));
    assert_eq!(drill.props["CML2_ARTICLE"], json!("DR-100"));
    assert_eq!(drill.props["CML2_MANUFACTURER"], json!("ООО «Акме»"));
    assert!(drill.props["CML2_TRAITS"]
        .as_array()
        .unwrap()
        .contains(&json!("ВидНоменклатуры: Товар")));
    assert!(
        !element(&records, "t-old").active,
        "a product deleted in 1C is inactive"
    );

    assert_eq!(conv.files.len(), 1);
    assert_eq!(
        conv.files[0].pictures,
        ["import_files/aa/aa11.jpg", "import_files/aa/aa12.jpg"]
    );
}

#[test]
fn offers_go_to_sku_iblock_with_prices_and_stock() {
    let mut conv = Converter::new(State::default());
    convert(&mut conv, "cml2/import.xml");
    let records = convert(&mut conv, "cml2/offers.xml");

    let types: Vec<_> = records
        .iter()
        .filter_map(|r| {
            if let Record::PriceType(t) = r {
                Some((t.xml_id.as_str(), t.sort))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(types, [("pt-retail", 100), ("pt-opt", 200)]);

    let prices: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Price(p) => Some((
                p.iblock.as_str(),
                p.xml_id.as_str(),
                p.amount.as_str(),
                p.currency.as_str(),
                p.quantity_from,
            )),
            _ => None,
        })
        .collect();
    let catalog = "osnovnoy_katalog_tovarov";
    let sku = "osnovnoy_katalog_tovarov_offers";
    assert_eq!(
        prices,
        [
            (catalog, "t-drill-100", "4990", "RUB", None),
            (catalog, "t-drill-100", "4500.5", "RUB", None),
            (catalog, "t-drill-100", "4300", "RUB", Some(10)),
            (sku, "t-saw-1#c-blue", "2490", "RUB", None),
        ]
    );

    let Some(Record::Offer(offer)) = records.iter().find(|r| matches!(r, Record::Offer(_))) else {
        panic!()
    };
    assert_eq!(
        (offer.product_iblock.as_str(), offer.product_xml_id.as_str()),
        (catalog, "t-saw-1")
    );
    assert_eq!(offer.element.iblock, sku);
    let sku_header = records
        .iter()
        .position(|r| matches!(r, Record::Iblock(h) if h.code == sku))
        .unwrap();
    let first_offer = records
        .iter()
        .position(|r| matches!(r, Record::Offer(_)))
        .unwrap();
    assert!(
        sku_header < first_offer,
        "the offers infoblock comes before the offers"
    );

    let stock: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Stock(s) => Some((s.xml_id.as_str(), s.store.as_deref(), s.quantity.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        stock,
        [
            ("t-drill-100", Some("s-main"), "10"),
            ("t-drill-100", Some("s-2"), "2"),
            ("t-drill-100", None, "12"),
            ("t-saw-1#c-blue", None, "0.5"),
        ]
    );
}

#[test]
fn cml31_package_shares_state_between_parts() {
    let mut conv = Converter::new(State::default());
    let import = convert(&mut conv, "cml31/import0_1.xml");
    assert!(conv.only_changes());
    let catalog = match &import[0] {
        Record::Iblock(h) => h.code.clone(),
        other => panic!("{other:?}"),
    };
    // The state outlives the session: later parts are read by a new converter.
    let state: State = serde_json::from_str(&serde_json::to_string(conv.state()).unwrap()).unwrap();
    let mut conv = Converter::new(state);
    let offers = convert(&mut conv, "cml31/offers0_1.xml");
    let f41 = element(&offers, "t-boot#f-41");
    assert_eq!(f41.props["RAZMER"], json!("41"));
    assert!(offers.iter().any(|r| matches!(r, Record::Property(p) if p.iblock == format!("{catalog}_offers") && p.property.code == "RAZMER")));

    let prices = convert(&mut conv, "cml31/prices0_1.xml");
    assert!(
        prices.iter().all(|r| !matches!(r, Record::Offer(_))),
        "the prices file does not touch offers"
    );
    assert!(prices
        .iter()
        .any(|r| matches!(r, Record::Price(p) if p.amount == "7990")));
    let rests = convert(&mut conv, "cml31/rests0_1.xml");
    assert!(rests
        .iter()
        .any(|r| matches!(r, Record::Stock(s) if s.store.as_deref() == Some("s-31"))));
}

#[test]
fn offers_before_catalog_are_refused() {
    let mut conv = Converter::new(State::default());
    let file = std::fs::File::open(fixture("cml2/offers.xml")).unwrap();
    let err = Records::new(Parser::new(file).unwrap(), &mut conv)
        .find_map(Result::err)
        .unwrap();
    assert!(matches!(err, Error::Value(m) if m.contains("unknown catalog")));
}

/// Picture paths from XML: only inside the exchange directory.
#[test]
fn picture_paths_outside_exchange_folder_are_dropped() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<КоммерческаяИнформация><Каталог><Ид>c</Ид><Наименование>К</Наименование><Товары>
<Товар><Ид>t</Ид><Наименование>Т</Наименование>
<Картинка>/etc/passwd</Картинка><Картинка>../../config.toml</Картинка>
<Картинка>import_files/../../../data/bystrex.db</Картинка><Картинка>C:\boot.ini</Картинка>
<Картинка>import_files/ok.jpg</Картинка></Товар></Товары></Каталог></КоммерческаяИнформация>"#;
    let mut conv = Converter::new(State::default());
    let records: Vec<_> = Records::new(Parser::new(xml.as_bytes()).unwrap(), &mut conv)
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(records.iter().any(|r| matches!(r, Record::Element(_))));
    assert_eq!(conv.files[0].pictures, ["import_files/ok.jpg"]);
    assert_eq!(conv.warnings.len(), 4, "{:?}", conv.warnings);
}

/// The catalog does not take an infoblock code that already exists on the site.
#[test]
fn catalog_code_avoids_reserved_iblocks() {
    let mut conv = Converter::new(State::default());
    conv.reserve(["osnovnoy_katalog_tovarov".to_owned()]);
    let records = convert(&mut conv, "cml2/import.xml");
    let Record::Iblock(iblock) = &records[0] else {
        panic!()
    };
    assert_eq!(iblock.code, "osnovnoy_katalog_tovarov_1");
}
