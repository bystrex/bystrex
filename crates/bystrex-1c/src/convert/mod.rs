//! CommerceML → records of the open import format.
//!
//! The 1C exchange and migration write to the database through one import keyed by
//! `xml_id`, so loading the same file again duplicates nothing. The converter streams:
//! it keeps in memory only the classifier until the catalog header, hashes of issued
//! codes and the [`State`] with infoblock and property codes that later files of the
//! package need (offers refer to properties from `import.xml`).

mod classifier;
mod codes;
mod goods;

use std::collections::BTreeMap;
use std::io::Read;

use bystrex_core::migrate::Record;
use bystrex_core::schema::PropertyType;
use serde::{Deserialize, Serialize};

use crate::cml::{Item, Parser};
use crate::Error;
pub use codes::safe_path;

/// How many classifier records may be held before the `Каталог` header.
const MAX_PENDING: usize = 200_000;

/// What the converter remembers between package files and exchange sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// Catalogs by `Ид`.
    pub catalogs: BTreeMap<String, CatalogState>,
    /// Classifier `Ид` → catalog `Ид`.
    pub classifiers: BTreeMap<String, String>,
    /// Price types: `Ид` → the type's currency (ISO).
    pub price_types: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CatalogState {
    /// Goods infoblock code; offers use `<code>_offers`.
    pub code: String,
    pub name: String,
    /// Classifier properties by `Ид`.
    pub props: BTreeMap<String, PropState>,
}

impl CatalogState {
    pub fn offers_code(&self) -> String {
        format!("{}_offers", self.code)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PropState {
    pub code: String,
    pub name: String,
    pub kind: PropertyType,
    pub multiple: bool,
    /// List options: `ИдЗначения` → value, in file order.
    pub values: Vec<(String, String)>,
}

/// Product files from XML: paths are already checked by [`safe_path`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileRef {
    pub iblock: String,
    pub xml_id: String,
    pub pictures: Vec<String>,
    pub files: Vec<String>,
}

enum Mode {
    Start,
    /// Classifier without a catalog: records wait for the header.
    Classifier(String),
    Catalog {
        id: String,
        only_changes: bool,
    },
    Offers {
        catalog: String,
        sku_ready: bool,
    },
}

/// Turns the [`Item`]s of one file into import records.
pub struct Converter {
    state: State,
    mode: Mode,
    pending: Vec<Item>,
    section_sort: i64,
    price_type_sort: i64,
    /// Price type `Ид`s of this file: a repeat rejects the whole exchange.
    price_type_ids: std::collections::HashSet<String>,
    store_sort: i64,
    only_changes: bool,
    /// Properties whose schemas already went to the offers infoblock in this file.
    sku_props: Vec<String>,
    reserved: std::collections::HashSet<String>,
    /// Warnings: the exchange continues and the administrator sees them in the log.
    pub warnings: Vec<String>,
    /// Product pictures and files: the exchange layer copies them.
    pub files: Vec<FileRef>,
    /// Group `Ид`s of the file: sections missing here are deactivated after
    /// a full export.
    pub groups: Vec<String>,
    /// Infoblock codes of catalogs that came as a full export.
    pub full_catalogs: Vec<String>,
}

impl Converter {
    pub fn new(state: State) -> Self {
        Self {
            state,
            mode: Mode::Start,
            pending: Vec::new(),
            section_sort: 100,
            price_type_sort: 0,
            price_type_ids: std::collections::HashSet::new(),
            store_sort: 0,
            only_changes: false,
            sku_props: Vec::new(),
            reserved: Default::default(),
            warnings: Vec::new(),
            files: Vec::new(),
            groups: Vec::new(),
            full_catalogs: Vec::new(),
        }
    }

    /// The file is a changes-only export: whatever is missing from it is not deactivated.
    pub fn only_changes(&self) -> bool {
        self.only_changes
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn into_state(self) -> State {
        self.state
    }

    /// The catalog the records belong to, and its state.
    fn catalog(&self) -> Option<(&String, &CatalogState)> {
        let id = match &self.mode {
            Mode::Catalog { id, .. } => id,
            Mode::Offers { catalog, .. } => catalog,
            Mode::Classifier(cls) => self.state.classifiers.get(cls)?,
            Mode::Start => return None,
        };
        self.state.catalogs.get_key_value(id)
    }

    pub fn push(&mut self, item: Item, out: &mut Vec<Record>) -> Result<(), Error> {
        match item {
            Item::Classifier(h) => {
                // Classifier of an already known catalog (part of a 3.1 package):
                // the infoblock record is needed so new properties reach the schema.
                if let Some(catalog) = self.state.classifiers.get(&h.id).cloned() {
                    let header = crate::cml::Header {
                        id: catalog,
                        ..Default::default()
                    };
                    self.open_catalog(&header, out);
                }
                self.mode = Mode::Classifier(h.id);
                Ok(())
            }
            Item::Catalog(h) => {
                self.only_changes |= h.only_changes;
                self.open_catalog(&h, out);
                if let Some(code) = self.state.catalogs.get(&h.id).map(|c| c.code.clone()) {
                    if !h.only_changes && !self.full_catalogs.contains(&code) {
                        self.full_catalogs.push(code);
                    }
                }
                self.mode = Mode::Catalog {
                    id: h.id,
                    only_changes: h.only_changes,
                };
                for item in std::mem::take(&mut self.pending) {
                    self.push(item, out)?;
                }
                Ok(())
            }
            Item::Offers(h) => {
                self.only_changes |= h.only_changes;
                if !self.state.catalogs.contains_key(&h.catalog_id) {
                    return Err(Error::Value(format!(
                        "offer package refers to unknown catalog \"{}\": import.xml is loaded first",
                        h.catalog_id
                    )));
                }
                self.mode = Mode::Offers {
                    catalog: h.catalog_id,
                    sku_ready: false,
                };
                Ok(())
            }
            Item::Group(_) | Item::Property(_) if self.catalog().is_none() => {
                if self.pending.len() >= MAX_PENDING {
                    return Err(Error::Limit(format!(
                        "more than {MAX_PENDING} classifier records before the catalog header"
                    )));
                }
                self.pending.push(item);
                Ok(())
            }
            Item::Group(g) => {
                self.group(g, out);
                Ok(())
            }
            Item::Property(p) => {
                self.property(p, out);
                Ok(())
            }
            Item::PriceType(t) => self.price_type(t, out),
            Item::Store(s) => {
                self.store_sort += 100;
                out.push(Record::Store(bystrex_core::migrate_catalog::StoreRecord {
                    xml_id: s.id,
                    name: s.name,
                    active: true,
                    sort: self.store_sort,
                }));
                Ok(())
            }
            Item::Product(p) => match &self.mode {
                Mode::Catalog { .. } => {
                    self.product(p, out);
                    Ok(())
                }
                _ => Err(Error::Value(format!(
                    "product \"{}\" outside the Каталог section",
                    p.id
                ))),
            },
            Item::Offer(o) => match &self.mode {
                Mode::Offers { .. } => {
                    self.offer(o, out);
                    Ok(())
                }
                _ => Err(Error::Value(format!(
                    "offer \"{}\" outside an offer package",
                    o.id
                ))),
            },
        }
    }

    /// End of file: a classifier without a catalog is allowed only if the catalog
    /// is known from earlier files.
    pub fn finish(&mut self) -> Result<(), Error> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let cls = match &self.mode {
            Mode::Classifier(cls) => cls.as_str(),
            _ => "",
        };
        Err(Error::Value(format!(
            "classifier \"{cls}\" is not bound to a catalog: the file has no Каталог section"
        )))
    }

    fn only_changes_now(&self) -> bool {
        match &self.mode {
            Mode::Catalog { only_changes, .. } => *only_changes,
            _ => true,
        }
    }
}

/// File records one at a time: parsing and conversion go together and the file
/// is never read into memory whole.
pub struct Records<'c, R: Read> {
    parser: Parser<R>,
    conv: &'c mut Converter,
    out: std::collections::VecDeque<Record>,
    buf: Vec<Record>,
    done: bool,
    sink: Option<FileSink<'c>>,
}

type FileSink<'c> = Box<dyn FnMut(FileRef) + Send + 'c>;

impl<'c, R: Read> Records<'c, R> {
    pub fn new(parser: Parser<R>, conv: &'c mut Converter) -> Self {
        Self {
            parser,
            conv,
            out: Default::default(),
            buf: Vec::new(),
            done: false,
            sink: None,
        }
    }

    /// Product files go to `sink` as they are parsed instead of piling up
    /// in [`Converter::files`]: on a million products that is hundreds of megabytes.
    pub fn on_files(mut self, sink: impl FnMut(FileRef) + Send + 'c) -> Self {
        self.sink = Some(Box::new(sink));
        self
    }
}

impl<R: Read> Iterator for Records<'_, R> {
    type Item = Result<Record, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(record) = self.out.pop_front() {
                return Some(Ok(record));
            }
            if self.done {
                return None;
            }
            let step = match self.parser.next_item() {
                Ok(Some(item)) => self.conv.push(item, &mut self.buf),
                Ok(None) => {
                    self.done = true;
                    self.conv.finish()
                }
                Err(e) => Err(e),
            };
            if let Err(e) = step {
                self.done = true;
                return Some(Err(e));
            }
            self.out.extend(self.buf.drain(..));
            if let Some(sink) = &mut self.sink {
                self.conv.files.drain(..).for_each(&mut **sink);
            }
        }
    }
}
