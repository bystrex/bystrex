//! CommerceML 2.x and 3.1 records and streaming parsing of exchange files.
//!
//! One parser reads every exchange file: `import.xml` (classifier
//! and goods), `offers.xml` (offers, prices, stock), and in 3.1 also
//! `prices*.xml`, `rests*.xml` and other package parts: they use the same
//! element names, only the content differs.

mod fields;
mod input;
mod parser;

pub use parser::{Limits, Parser};

use bystrex_core::money::Fixed;

/// An exchange file record, in order of appearance.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// `Классификатор` header (`Ид`, `Наименование`): comes before its
    /// groups, properties, price types and warehouses.
    Classifier(Header),
    /// `Каталог` header: comes before its goods.
    Catalog(Header),
    /// `ПакетПредложений` or `ИзмененияПакетаПредложений` header (then
    /// `only_changes`): comes before price types, warehouses and offers.
    Offers(Header),
    /// Classifier group; the parent always comes before its children.
    Group(Group),
    Property(Property),
    PriceType(PriceType),
    Store(Store),
    Product(Product),
    Offer(Offer),
}

/// Catalog or offer package header.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub id: String,
    pub name: String,
    pub classifier_id: String,
    /// `ИдКаталога` of the offer package.
    pub catalog_id: String,
    /// `СодержитТолькоИзменения`: a changes-only export, not a full one.
    pub only_changes: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub parent: Option<String>,
    pub description: String,
    /// `ПометкаУдаления` = `true` or `Статус` = `Удален`.
    pub deleted: bool,
}

/// Classifier property.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Property {
    pub id: String,
    pub name: String,
    /// `ТипЗначений`: `Строка`, `Число`, `Справочник`, `Дата`…
    pub kind: String,
    pub multiple: bool,
    /// Directory options: `ИдЗначения` → `Значение`.
    pub values: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PriceType {
    pub id: String,
    pub name: String,
    /// Currency as written in the file: `руб`, `RUB`, `643`.
    pub currency: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Store {
    pub id: String,
    pub name: String,
    /// `Адрес/Представление`.
    pub address: String,
}

/// A "name — value" pair: an attribute, a characteristic, a tax rate.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pair {
    pub name: String,
    pub value: String,
}

/// Product property value: property `Ид` and value (for a directory, `ИдЗначения`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropValue {
    pub id: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unit {
    /// OKEI code: `796` is a piece.
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Product {
    pub id: String,
    pub article: String,
    pub barcode: String,
    pub name: String,
    /// `ПолноеНаименование` or the "Полное наименование" attribute.
    pub full_name: String,
    pub description: String,
    pub pictures: Vec<String>,
    /// `Файл`: paths inside the exchange directory.
    pub files: Vec<String>,
    /// `Вес`, kg.
    pub weight: Option<Fixed>,
    pub unit: Option<Unit>,
    pub groups: Vec<String>,
    pub manufacturer: String,
    pub props: Vec<PropValue>,
    pub requisites: Vec<Pair>,
    pub taxes: Vec<Pair>,
    /// `Статус` = `Удален` or `ПометкаУдаления` = `true`.
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Price {
    pub type_id: String,
    pub amount: Fixed,
    pub currency: String,
    pub unit: String,
    /// Unit `Коэффициент`; 1 by default.
    pub ratio: Fixed,
    /// Price tier: `КоличествоОт` and `КоличествоДо`.
    pub quantity_from: Option<Fixed>,
    pub quantity_to: Option<Fixed>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoreAmount {
    pub store_id: String,
    pub quantity: Fixed,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Offer {
    /// `Ид` as in the file: `product` or `product#characteristic`.
    pub id: String,
    pub product_id: String,
    /// The part after `#`: the offer is a product variant.
    pub variant: Option<String>,
    pub name: String,
    pub article: String,
    pub barcode: String,
    pub features: Vec<Pair>,
    pub props: Vec<PropValue>,
    pub prices: Vec<Price>,
    /// Total stock, if the file has it.
    pub quantity: Option<Fixed>,
    pub stores: Vec<StoreAmount>,
    pub deleted: bool,
}

impl Offer {
    pub(crate) fn split_id(&mut self) {
        match self.id.split_once('#') {
            Some((product, variant)) if !variant.is_empty() => {
                self.product_id = product.to_owned();
                self.variant = Some(variant.to_owned());
            }
            Some((product, _)) => self.product_id = product.to_owned(),
            None => self.product_id = self.id.clone(),
        }
    }
}
