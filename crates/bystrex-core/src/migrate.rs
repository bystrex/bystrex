//! Open import format: `.json` and `.ndjson`.

use std::fs::File;
use std::io::{BufRead, BufReader, Lines};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::CoreError;
pub use crate::migrate_file::MediaRecord;
use crate::schema::{IblockHeader, PropertySchema};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Manifest {
    pub format: u32,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub source_encoding: Option<String>,
    #[serde(default)]
    pub counts: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct SeoValues {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub h1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PropertyRecord {
    pub iblock: String,
    #[serde(flatten)]
    pub property: PropertySchema,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct SectionRecord {
    pub iblock: String,
    /// ID in the previous system; kept as is, addresses with `#ID#` rely on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub xml_id: String,
    #[serde(default)]
    pub parent_xml_id: Option<String>,
    pub code: String,
    pub name: String,
    #[serde(default = "default_sort")]
    pub sort: i64,
    #[serde(default = "default_true")]
    pub active: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub legacy_path: Option<String>,
    #[serde(default)]
    pub seo: SeoValues,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ElementRecord {
    pub iblock: String,
    /// ID in the previous system; kept as is, addresses with `#ID#` rely on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub xml_id: String,
    #[serde(default)]
    pub section_xml_id: Option<String>,
    /// Additional element sections (besides the main `section_xml_id`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_section_xml_ids: Vec<String>,
    pub code: String,
    pub name: String,
    #[serde(default = "default_sort")]
    pub sort: i64,
    #[serde(default = "default_true")]
    pub active: bool,
    /// Activity start date, ISO 8601.
    #[serde(default)]
    pub active_from: Option<String>,
    /// Activity end date, ISO 8601.
    #[serde(default)]
    pub active_to: Option<String>,
    /// Creation date on the previous site, ISO 8601; without it, the import time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Modification date on the previous site, ISO 8601; without it, the import time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub preview_text: Option<String>,
    #[serde(default)]
    pub detail_text: Option<String>,
    /// Preview text type: `text` (line breaks become `<br />`) or `html`;
    /// if not set, by content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_text_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_text_type: Option<String>,
    /// Images: IDs of `media` records from the same import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_picture: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_picture: Option<i64>,
    /// Comma-separated tags (`TAGS`): `office, city`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<String>,
    #[serde(default)]
    pub props: Map<String, Value>,
    #[serde(default)]
    pub legacy_path: Option<String>,
    #[serde(default)]
    pub seo: SeoValues,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PageRecord {
    /// Address on the new site: `/about/`.
    pub path: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub legacy_path: Option<String>,
    /// Page content. Output as is: `{{` and `{%` in it are not executed.
    #[serde(default)]
    pub html: String,
    /// The previous site page's source PHP instead of `html`: translated by
    /// `bystrex migrate template`, component calls become block calls.
    #[serde(default)]
    pub php: Option<String>,
    /// Page properties (`SetPageProperty`): `keywords`, `robots`, custom ones.
    #[serde(default)]
    pub properties: std::collections::BTreeMap<String, String>,
}

/// A page translated from PHP: the body is a Jinja template, notes are for `MIGRATION.md`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConvertedPage {
    pub title: Option<String>,
    pub description: Option<String>,
    pub properties: std::collections::BTreeMap<String, String>,
    pub body: String,
    pub notes: Vec<String>,
}

/// PHP page translation; the core does not depend on the converter, the CLI passes it in.
pub type PageConvert = fn(&str) -> Result<ConvertedPage, String>;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RedirectRecord {
    pub from: String,
    pub to: String,
    #[serde(default = "default_code")]
    pub code: u16,
}

fn default_sort() -> i64 {
    500
}
fn default_true() -> bool {
    true
}
fn default_code() -> u16 {
    301
}

/// Deleting an object when syncing changes with the previous site.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DeleteRecord {
    pub entity: DeleteEntity,
    /// Infoblock of the element or section.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub iblock: String,
    /// Reference book of the record (`entity = "reference_item"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reference: String,
    pub xml_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeleteEntity {
    Element,
    Section,
    ReferenceItem,
}

/// One record of the import stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Iblock(IblockHeader),
    Property(PropertyRecord),
    Section(SectionRecord),
    Element(ElementRecord),
    Page(PageRecord),
    /// Include area: a file in `areas/`.
    Area(crate::areas::AreaRecord),
    /// Static pages folder (`.section.php`): `pages/<folder>/_section.toml`.
    Folder(crate::page_dirs::FolderRecord),
    /// Folder menu (`.<type>.menu.php`): `menu/<type>.toml`.
    Menu(crate::migrate_menu::MenuRecord),
    Redirect(RedirectRecord),
    /// Web form: `forms/<code>.toml`.
    Form(crate::migrate_form::FormRecord),
    /// Site: `[[site]]` in `bystrex.toml`.
    Site(crate::migrate_site::SiteRecord),
    /// User group with module permissions.
    Group(crate::migrate_group::GroupRecord),
    /// Group permissions on an infoblock.
    IblockRights(crate::migrate_group::IblockRightsRecord),
    /// Mail event type.
    MailType(crate::migrate_mail::MailTypeRecord),
    /// Mail or SMS template.
    MailTemplate(crate::migrate_mail::MailTemplateRecord),
    Media(MediaRecord),
    /// A file from texts: only a copy in `data/upload/`.
    File(crate::migrate_file::FileRecord),
    /// Reference book (Highload block): `schema/<code>.auto.toml`.
    Reference(crate::migrate_reference::ReferenceRecord),
    /// Reference book record.
    ReferenceItem(Box<crate::migrate_reference::ReferenceItemRecord>),
    /// Audit of the previous site: the `MIGRATION.md` checklist.
    Audit(crate::migrate_audit::AuditRecord),
    /// A file from the previous site's `/local/`: a copy in `legacy/` and `bystrex migrate template`.
    Code(crate::migrate_code::CodeRecord),
    PriceType(crate::migrate_catalog::PriceTypeRecord),
    Store(crate::migrate_catalog::StoreRecord),
    Offer(Box<crate::migrate_catalog::OfferRecord>),
    Price(crate::migrate_catalog::PriceRecord),
    Stock(crate::migrate_catalog::StockRecord),
    /// Deleting an element or section (`step=changes`).
    Delete(DeleteRecord),
    /// A record kind this core version does not migrate (with its name).
    Unsupported(String),
}

/// Format record kinds the core does not accept yet.
const LATER_KINDS: &[&str] = &["user", "order"];

impl Record {
    pub fn from_value(mut value: Value) -> Result<Self, CoreError> {
        let kind = value
            .as_object_mut()
            .and_then(|o| o.remove("kind"))
            .and_then(|k| k.as_str().map(str::to_owned))
            .ok_or_else(|| CoreError::Migrate("the record has no string field kind".into()))?;
        fn de<T: serde::de::DeserializeOwned>(kind: &str, v: Value) -> Result<T, CoreError> {
            serde_json::from_value(v).map_err(|e| CoreError::Migrate(format!("record {kind}: {e}")))
        }
        Ok(match kind.as_str() {
            "iblock" => Record::Iblock(de(&kind, value)?),
            "property" => Record::Property(de(&kind, value)?),
            "section" => Record::Section(de(&kind, value)?),
            "element" => Record::Element(de(&kind, value)?),
            "page" => Record::Page(de(&kind, value)?),
            "area" => Record::Area(de(&kind, value)?),
            "folder" => Record::Folder(de(&kind, value)?),
            "menu" => Record::Menu(de(&kind, value)?),
            "redirect" => Record::Redirect(de(&kind, value)?),
            "form" => Record::Form(de(&kind, value)?),
            "site" => Record::Site(de(&kind, value)?),
            "group" => Record::Group(de(&kind, value)?),
            "iblock_rights" => Record::IblockRights(de(&kind, value)?),
            "mail_type" => Record::MailType(de(&kind, value)?),
            "mail_template" => Record::MailTemplate(de(&kind, value)?),
            "media" => Record::Media(de(&kind, value)?),
            "file" => Record::File(de(&kind, value)?),
            "reference" => Record::Reference(de(&kind, value)?),
            "reference_item" => Record::ReferenceItem(Box::new(de(&kind, value)?)),
            "audit" => Record::Audit(de(&kind, value)?),
            "code" => Record::Code(de(&kind, value)?),
            "price_type" => Record::PriceType(de(&kind, value)?),
            "store" => Record::Store(de(&kind, value)?),
            "offer" => Record::Offer(Box::new(de(&kind, value)?)),
            "price" => Record::Price(de(&kind, value)?),
            "stock" => Record::Stock(de(&kind, value)?),
            "delete" => Record::Delete(de(&kind, value)?),
            k if LATER_KINDS.contains(&k) => Record::Unsupported(kind),
            _ => {
                return Err(CoreError::Migrate(format!(
                    "unknown record kind \"{kind}\""
                )))
            }
        })
    }
}

enum Source {
    Memory(std::vec::IntoIter<Value>),
    Lines(Lines<BufReader<File>>, usize),
}

/// Reads an import file. `.ndjson` is read line by line and never loaded into memory whole.
pub struct Reader {
    pub manifest: Manifest,
    source: Source,
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        let file = File::open(path).map_err(|e| CoreError::io(path, e))?;
        let is_ndjson = path.extension().and_then(|e| e.to_str()) == Some("ndjson");
        let (manifest, source) = if is_ndjson {
            let mut lines = BufReader::new(file).lines();
            let first = lines
                .next()
                .ok_or_else(|| CoreError::Migrate("the file is empty".into()))?
                .map_err(|e| CoreError::io(path, e))?;
            let mut value: Value = serde_json::from_str(&first)
                .map_err(|e| CoreError::Migrate(format!("line 1: {e}")))?;
            let kind = value.as_object_mut().and_then(|o| o.remove("kind"));
            if kind.as_ref().and_then(Value::as_str) != Some("manifest") {
                return Err(CoreError::Migrate(
                    "the first record must be a manifest (kind = \"manifest\")".into(),
                ));
            }
            (value, Source::Lines(lines, 1))
        } else {
            let mut doc: Value = serde_json::from_reader(BufReader::new(file))
                .map_err(|e| CoreError::Migrate(e.to_string()))?;
            let manifest = doc
                .get_mut("manifest")
                .map(Value::take)
                .ok_or_else(|| CoreError::Migrate("the document has no manifest field".into()))?;
            let records = match doc.get_mut("records").map(Value::take) {
                Some(Value::Array(items)) => items,
                _ => {
                    return Err(CoreError::Migrate(
                        "the document has no records array".into(),
                    ))
                }
            };
            (manifest, Source::Memory(records.into_iter()))
        };
        let manifest: Manifest = serde_json::from_value(manifest)
            .map_err(|e| CoreError::Migrate(format!("manifest: {e}")))?;
        if manifest.format != FORMAT_VERSION {
            return Err(CoreError::Migrate(format!(
                "format version {} is not supported, expected {FORMAT_VERSION}",
                manifest.format
            )));
        }
        Ok(Self { manifest, source })
    }
}

impl Iterator for Reader {
    type Item = Result<Record, CoreError>;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.source {
            Source::Memory(items) => items.next().map(Record::from_value),
            Source::Lines(lines, line_no) => loop {
                let line = match lines.next()? {
                    Ok(line) => line,
                    Err(e) => return Some(Err(CoreError::Migrate(e.to_string()))),
                };
                *line_no += 1;
                if line.trim().is_empty() {
                    continue;
                }
                let n = *line_no;
                return Some(
                    serde_json::from_str::<Value>(&line)
                        .map_err(|e| CoreError::Migrate(format!("line {n}: {e}")))
                        .and_then(Record::from_value),
                );
            },
        }
    }
}
