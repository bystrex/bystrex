//! Fields of the current record and its nested parts.

use super::parser::is_true;
use super::{
    Item, Offer, Pair, Price, PriceType, Product, PropValue, Property, Store, StoreAmount, Unit,
};
use bystrex_core::money::Fixed;

use crate::Error;

/// The top-level record being read.
pub(super) enum Cur {
    Property(Property),
    PriceType(PriceType),
    Store(Store),
    Product(Product),
    Offer(Offer),
}

/// A nested part of a record: a directory option, a property value, a price…
pub(super) enum Sub {
    Enum(String, String),
    Prop(PropValue),
    Pair(Pair),
    Price(Price),
    Stock(StoreAmount),
}

type Attr<'a> = dyn Fn(&str) -> Result<Option<String>, Error> + 'a;

impl Cur {
    pub(super) fn open(name: &str, parent: &str, attr: &Attr<'_>) -> Result<Option<Cur>, Error> {
        let deleted = || -> Result<bool, Error> {
            Ok(attr("Статус")?.as_deref() == Some("Удален"))
        };
        Ok(match (name, parent) {
            ("Свойство" | "СвойствоНоменклатуры", "Свойства") => {
                Some(Cur::Property(Property::default()))
            }
            ("ТипЦены", "ТипыЦен") => Some(Cur::PriceType(PriceType::default())),
            ("Склад", "Склады") => Some(Cur::Store(Store::default())),
            ("Товар", "Товары") => Some(Cur::Product(Product {
                deleted: deleted()?,
                ..Product::default()
            })),
            ("Предложение", "Предложения") => Some(Cur::Offer(Offer {
                deleted: deleted()?,
                ..Offer::default()
            })),
            _ => None,
        })
    }

    /// Attributes of nested elements: unit code, warehouse stock in attributes.
    pub(super) fn attrs(
        &mut self,
        name: &str,
        parent: &str,
        attr: &Attr<'_>,
        max: usize,
    ) -> Result<(), Error> {
        match (self, name, parent) {
            (Cur::Product(p), "БазоваяЕдиница", "Товар") => {
                p.unit.get_or_insert_with(Unit::default).code = attr("Код")?.unwrap_or_default();
            }
            (Cur::Offer(o), "Склад", "Предложение") => {
                if let Some(store_id) = attr("ИдСклада")? {
                    let raw = attr("КоличествоНаСкладе")?.unwrap_or_default();
                    let quantity = number("КоличествоНаСкладе", &raw)?;
                    push(&mut o.stores, StoreAmount { store_id, quantity }, max)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Text field at depth `rel` below the record element.
    pub(super) fn field(
        &mut self,
        name: &str,
        parent: &str,
        rel: usize,
        value: &str,
        max: usize,
    ) -> Result<(), Error> {
        let v = || value.to_owned();
        match (self, rel) {
            (Cur::Property(p), 1) => match name {
                "Ид" => p.id = v(),
                "Наименование" => p.name = v(),
                "ТипЗначений" => p.kind = v(),
                "Множественное" => p.multiple = is_true(value),
                _ => {}
            },
            (Cur::PriceType(t), 1) => match name {
                "Ид" => t.id = v(),
                "Наименование" => t.name = v(),
                "Валюта" => t.currency = v(),
                _ => {}
            },
            (Cur::Store(s), 1) => match name {
                "Ид" => s.id = v(),
                "Наименование" => s.name = v(),
                _ => {}
            },
            (Cur::Store(s), 2) if name == "Представление" && parent == "Адрес" => {
                s.address = v()
            }
            (Cur::Product(p), 1) => match name {
                "Ид" => p.id = v(),
                "Артикул" => p.article = v(),
                "Штрихкод" => p.barcode = v(),
                "Наименование" => p.name = v(),
                "ПолноеНаименование" => p.full_name = v(),
                "Описание" => p.description = v(),
                "Картинка" if !value.is_empty() => push(&mut p.pictures, v(), max)?,
                "Файл" if !value.is_empty() => push(&mut p.files, v(), max)?,
                "Вес" if !value.is_empty() => p.weight = Some(number(name, value)?),
                "БазоваяЕдиница" => {
                    p.unit.get_or_insert_with(Unit::default).name = v()
                }
                "Статус" => p.deleted |= value == "Удален",
                "ПометкаУдаления" => p.deleted |= is_true(value),
                _ => {}
            },
            (Cur::Product(p), 2) => match (name, parent) {
                ("Ид", "Группы") if !value.is_empty() => push(&mut p.groups, v(), max)?,
                ("Наименование", "Изготовитель") => p.manufacturer = v(),
                _ => {}
            },
            (Cur::Offer(o), 1) => match name {
                "Ид" => o.id = v(),
                "Наименование" => o.name = v(),
                "Артикул" => o.article = v(),
                "Штрихкод" => o.barcode = v(),
                "Количество" => o.quantity = Some(number(name, value)?),
                "Статус" => o.deleted |= value == "Удален",
                "ПометкаУдаления" => o.deleted |= is_true(value),
                _ => {}
            },
            (Cur::Offer(o), 3) if name == "Количество" && parent == "Остаток" => {
                o.quantity = Some(number(name, value)?);
            }
            _ => {}
        }
        Ok(())
    }

    /// The closed nested part `name` moves into the record.
    pub(super) fn attach(&mut self, name: &str, sub: Sub, max: usize) -> Result<(), Error> {
        match (self, sub) {
            (Cur::Property(p), Sub::Enum(id, value)) if !id.is_empty() => {
                push(&mut p.values, (id, value), max)
            }
            (Cur::Product(p), Sub::Prop(v)) => push(&mut p.props, v, max),
            (Cur::Offer(o), Sub::Prop(v)) => push(&mut o.props, v, max),
            (Cur::Product(p), Sub::Pair(pair)) => match name {
                "ЗначениеРеквизита" => {
                    if pair.name == "Полное наименование" && p.full_name.is_empty()
                    {
                        p.full_name = pair.value.clone();
                    }
                    push(&mut p.requisites, pair, max)
                }
                "СтавкаНалога" => push(&mut p.taxes, pair, max),
                _ => Ok(()),
            },
            (Cur::Offer(o), Sub::Pair(pair)) if name == "ХарактеристикаТовара" => {
                push(&mut o.features, pair, max)
            }
            (Cur::Offer(o), Sub::Price(price)) => push(&mut o.prices, price, max),
            (Cur::Offer(o), Sub::Stock(stock)) => push(&mut o.stores, stock, max),
            _ => Ok(()),
        }
    }

    pub(super) fn finish(self) -> Item {
        match self {
            Cur::Property(p) => Item::Property(p),
            Cur::PriceType(t) => Item::PriceType(t),
            Cur::Store(s) => Item::Store(s),
            Cur::Product(p) => Item::Product(p),
            Cur::Offer(mut o) => {
                o.split_id();
                Item::Offer(o)
            }
        }
    }
}

impl Sub {
    pub(super) fn open(name: &str, parent: &str, cur: &Cur) -> Option<Sub> {
        let goods = matches!(cur, Cur::Product(_) | Cur::Offer(_));
        let offer = matches!(cur, Cur::Offer(_));
        Some(match (name, parent) {
            ("Справочник" | "Вариант" | "ВариантЗначения", "ВариантыЗначений")
                if matches!(cur, Cur::Property(_)) =>
            {
                Sub::Enum(String::new(), String::new())
            }
            ("ЗначенияСвойства", "ЗначенияСвойств") if goods => {
                Sub::Prop(PropValue::default())
            }
            ("ЗначениеРеквизита", "ЗначенияРеквизитов")
            | ("ХарактеристикаТовара", "ХарактеристикиТовара")
            | ("СтавкаНалога", "СтавкиНалогов")
                if goods =>
            {
                Sub::Pair(Pair::default())
            }
            ("Цена", "Цены") if offer => Sub::Price(Price {
                ratio: Fixed::ONE,
                ..Price::default()
            }),
            ("Склад", "Остаток") | ("КоличествоНаСкладе", "КоличествоНаСкладах") if offer => {
                Sub::Stock(StoreAmount::default())
            }
            _ => return None,
        })
    }

    pub(super) fn field(&mut self, name: &str, value: &str, max: usize) -> Result<(), Error> {
        let v = || value.to_owned();
        match self {
            Sub::Enum(id, val) => match name {
                "ИдЗначения" | "Ид" => *id = v(),
                "Значение" => *val = v(),
                _ => {}
            },
            Sub::Prop(p) => match name {
                "Ид" => p.id = v(),
                "Значение" if !value.is_empty() => push(&mut p.values, v(), max)?,
                _ => {}
            },
            Sub::Pair(p) => match name {
                "Наименование" => p.name = v(),
                "Значение" | "Ставка" => p.value = v(),
                _ => {}
            },
            Sub::Price(p) => match name {
                "ИдТипаЦены" => p.type_id = v(),
                "ЦенаЗаЕдиницу" => p.amount = number(name, value)?,
                "Валюта" => p.currency = v(),
                "Единица" => p.unit = v(),
                "Коэффициент" if !value.is_empty() => p.ratio = number(name, value)?,
                "КоличествоОт" if !value.is_empty() => {
                    p.quantity_from = Some(number(name, value)?)
                }
                "КоличествоДо" if !value.is_empty() => {
                    p.quantity_to = Some(number(name, value)?)
                }
                _ => {}
            },
            Sub::Stock(s) => match name {
                "Ид" | "ИдСклада" => s.store_id = v(),
                "Количество" => s.quantity = number(name, value)?,
                _ => {}
            },
        }
        Ok(())
    }
}

fn number(field: &str, value: &str) -> Result<Fixed, Error> {
    Fixed::parse(value).ok_or_else(|| {
        let shown: String = value.chars().take(40).collect();
        Error::Value(format!("invalid number \"{shown}\" in <{field}>"))
    })
}

fn push<T>(list: &mut Vec<T>, value: T, max: usize) -> Result<(), Error> {
    if list.len() >= max {
        return Err(Error::Limit("too many values in one record".to_owned()));
    }
    list.push(value);
    Ok(())
}
