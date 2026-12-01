#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Parsing CommerceML files from `fixtures/1c/`.

use std::path::PathBuf;

use bystrex_1c::cml::{Group, Header, Item, Offer, Product};
use bystrex_1c::{Fixed, Parser};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/1c")
        .join(name)
}

fn parse(name: &str) -> Vec<Item> {
    let file = std::fs::File::open(fixture(name)).unwrap();
    Parser::new(file)
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn products(items: &[Item]) -> Vec<&Product> {
    items
        .iter()
        .filter_map(|i| {
            if let Item::Product(p) = i {
                Some(p)
            } else {
                None
            }
        })
        .collect()
}

fn offers(items: &[Item]) -> Vec<&Offer> {
    items
        .iter()
        .filter_map(|i| {
            if let Item::Offer(o) = i {
                Some(o)
            } else {
                None
            }
        })
        .collect()
}

fn num(s: &str) -> Fixed {
    Fixed::parse(s).unwrap()
}

#[test]
fn import_cml2_groups_properties_products() {
    let items = parse("cml2/import.xml");
    let groups: Vec<_> = items
        .iter()
        .filter_map(|i| {
            if let Item::Group(g) = i {
                Some(g)
            } else {
                None
            }
        })
        .collect();
    let g = |id: &str, name: &str, parent: Option<&str>| Group {
        id: id.into(),
        name: name.into(),
        parent: parent.map(Into::into),
        ..Group::default()
    };
    assert_eq!(
        groups,
        [
            &g("g-tools", "Инструменты", None),
            &g("g-drills", "Дрели", Some("g-tools")),
            &g("g-saws", "Пилы & лобзики", Some("g-tools")),
            &Group {
                description: "Лаки и краски".into(),
                deleted: true,
                ..g("g-paint", "Краски", None)
            },
        ]
    );
    let Some(Item::Property(brand)) = items
        .iter()
        .find(|i| matches!(i, Item::Property(p) if p.id == "p-brand"))
    else {
        panic!("no property p-brand");
    };
    assert_eq!(brand.kind, "Справочник");
    assert_eq!(
        brand.values,
        [
            ("v-acme".into(), "Акме".into()),
            ("v-bolt".into(), "Болт".into())
        ]
    );
    assert!(items
        .iter()
        .any(|i| matches!(i, Item::Property(p) if p.id == "p-color" && p.multiple)));

    let header = items
        .iter()
        .find_map(|i| {
            if let Item::Catalog(h) = i {
                Some(h)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(
        header,
        &Header {
            id: "cat-1".into(),
            name: "Основной каталог товаров".into(),
            classifier_id: "cls-1".into(),
            catalog_id: String::new(),
            only_changes: false,
        }
    );
    // The header comes before the goods.
    let pos = |pred: &dyn Fn(&Item) -> bool| items.iter().position(pred).unwrap();
    assert!(pos(&|i| matches!(i, Item::Catalog(_))) < pos(&|i| matches!(i, Item::Product(_))));

    let list = products(&items);
    assert_eq!(list.len(), 3);
    let drill = list[0];
    assert_eq!(drill.id, "t-drill-100");
    assert_eq!(drill.article, "DR-100");
    assert_eq!(drill.barcode, "4600000000017");
    assert_eq!(drill.name, "Дрель ударная 800 Вт");
    assert_eq!(drill.description, "<p>Дрель для дома и дачи</p>");
    assert_eq!(
        drill.pictures,
        ["import_files/aa/aa11.jpg", "import_files/aa/aa12.jpg"]
    );
    let unit = drill.unit.as_ref().unwrap();
    assert_eq!((unit.code.as_str(), unit.name.as_str()), ("796", "шт"));
    assert_eq!(drill.groups, ["g-drills"]);
    assert_eq!(drill.manufacturer, "ООО «Акме»");
    assert_eq!(drill.props.len(), 3);
    assert_eq!(drill.props[2].id, "p-color");
    assert_eq!(drill.props[2].values, ["синий", "чёрный"]);
    assert_eq!(drill.taxes[0].name, "НДС");
    assert_eq!(drill.taxes[0].value, "20");
    assert_eq!(drill.requisites.len(), 2);
    assert_eq!(drill.requisites[1].value, "Дрель ударная DR-100, 800 Вт");
    assert_eq!(drill.full_name, "Дрель ударная DR-100, 800 Вт");
    assert!(!drill.deleted);
    assert!(list[2].deleted, "Статус=\"Удален\"");
}

#[test]
fn windows_1251_matches_utf8() {
    assert_eq!(parse("cml2/import-cp1251.xml"), parse("cml2/import.xml"));
}

#[test]
fn offers_cml2_prices_and_stores() {
    let items = parse("cml2/offers.xml");
    let Item::Offers(header) = &items[0] else {
        panic!("the package header comes first")
    };
    assert_eq!(header.catalog_id, "cat-1");
    let types: Vec<_> = items
        .iter()
        .filter_map(|i| {
            if let Item::PriceType(t) = i {
                Some((t.id.as_str(), t.currency.as_str()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(types, [("pt-retail", "руб"), ("pt-opt", "RUB")]);
    let stores = items.iter().filter(|i| matches!(i, Item::Store(_))).count();
    assert_eq!(stores, 2);

    let list = offers(&items);
    let drill = list[0];
    assert_eq!(
        (drill.product_id.as_str(), drill.variant.as_deref()),
        ("t-drill-100", None)
    );
    assert_eq!(drill.prices.len(), 3);
    assert_eq!(drill.prices[2].quantity_from, Some(num("10")));
    assert_eq!(drill.prices[2].quantity_to, None);
    assert_eq!(drill.prices[0].amount.to_minor(2), Some(499_000));
    assert_eq!(drill.prices[1].amount.to_minor(2), Some(450_050));
    assert_eq!(drill.prices[1].ratio, Fixed::ONE);
    assert_eq!(drill.quantity, Some(num("12")));
    let stocks: Vec<_> = drill
        .stores
        .iter()
        .map(|s| (s.store_id.as_str(), s.quantity))
        .collect();
    assert_eq!(stocks, [("s-main", num("10")), ("s-2", num("2"))]);

    let saw = list[1];
    assert_eq!(
        (saw.product_id.as_str(), saw.variant.as_deref()),
        ("t-saw-1", Some("c-blue"))
    );
    assert_eq!(saw.features[0].value, "синий");
    assert_eq!(saw.prices[0].amount, num("2490"));
    assert_eq!(saw.quantity, Some(num("0.5")));
}

#[test]
fn cml31_package_in_parts() {
    let import = parse("cml31/import0_1.xml");
    let Some(Item::Catalog(h)) = import.iter().find(|i| matches!(i, Item::Catalog(_))) else {
        panic!()
    };
    assert!(h.only_changes);
    let boot = products(&import)[0];
    assert_eq!(boot.unit.as_ref().map(|u| u.code.as_str()), Some("715"));
    assert!(!boot.deleted);

    let offers_part = parse("cml31/offers0_1.xml");
    let list = offers(&offers_part);
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].variant.as_deref(), Some("f-42"));
    assert_eq!(list[1].props[0].values, ["v-42"]);

    let prices = parse("cml31/prices0_1.xml");
    assert!(prices
        .iter()
        .any(|i| matches!(i, Item::PriceType(t) if t.id == "pt-31")));
    assert_eq!(
        offers(&prices)[1].prices[0].amount.to_minor(2),
        Some(819_000)
    );

    let rests = parse("cml31/rests0_1.xml");
    let list = offers(&rests);
    assert_eq!(list[0].stores[0].store_id, "s-31");
    assert_eq!(list[0].stores[0].quantity, num("3"));
    assert_eq!(list[1].quantity, Some(Fixed(0)));
    assert_eq!(list[1].stores[0].store_id, "s-31", "КоличествоНаСкладах");
}
