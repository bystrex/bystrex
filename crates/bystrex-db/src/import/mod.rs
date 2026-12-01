//! Importing data from the open format. Idempotent by `xml_id`, writes in batches.

use std::collections::{BTreeMap, HashMap};

use lookups::Lookups;

use bystrex_core::migrate::{PageRecord, PropertyRecord, Record};
use bystrex_core::schema::IblockHeader;
use bystrex_core::CoreError;
use serde::Serialize;

use crate::error::DbError;
use crate::pool::Db;
use crate::urls::BATCH;

mod catalog;
mod catalog_bulk;
mod codes;
mod delete;
mod element;
pub(crate) mod group;
mod iblock;
mod known;
mod legacy;
mod lookups;
pub(crate) mod mail;
mod media;
mod reference;
mod section;
use element::put_element;
use iblock::ensure_iblock;
use iblock::{iblock_id, section_id};
use legacy::put_redirect;

use media::put_media;
use section::put_section;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub created: u64,
    pub updated: u64,
}

/// How many error texts the report keeps; the `error_count` counter counts them all.
const MAX_ERRORS: usize = 100;

/// Import result: what was migrated, what was not and why.
#[derive(Debug, Default, Serialize)]
pub struct ImportReport {
    pub counts: BTreeMap<&'static str, Counts>,
    /// Record kinds this core version does not migrate, and their counts.
    pub skipped: BTreeMap<String, u64>,
    pub errors: Vec<String>,
    pub error_count: u64,
    /// Schema from the import file: the caller writes it to `schema/*.auto.toml`.
    #[serde(skip)]
    pub iblocks: Vec<IblockHeader>,
    #[serde(skip)]
    pub properties: Vec<PropertyRecord>,
    /// Pages: the caller writes them to `pages/`.
    #[serde(skip)]
    pub pages: Vec<PageRecord>,
    /// Include areas: the caller writes them to `areas/`.
    #[serde(skip)]
    pub areas: Vec<bystrex_core::areas::AreaRecord>,
    /// Page folders: the caller writes `pages/<folder>/_section.toml`.
    #[serde(skip)]
    pub folders: Vec<bystrex_core::page_dirs::FolderRecord>,
    /// Menus: the caller writes `menu/<type>.toml`.
    #[serde(skip)]
    pub menus: Vec<bystrex_core::migrate_menu::MenuRecord>,
    /// Sites: the caller writes `[[site]]` to `bystrex.toml`.
    #[serde(skip)]
    pub sites: Vec<bystrex_core::migrate_site::SiteRecord>,
    /// Web forms: the caller writes `forms/<code>.toml`.
    #[serde(skip)]
    pub forms: Vec<bystrex_core::migrate_form::FormRecord>,
    /// Checklist lines about mail templates, for `MIGRATION.md`.
    #[serde(skip)]
    pub mail_notes: Vec<String>,
    /// Reference tables: the caller writes them to `schema/*.auto.toml`.
    #[serde(skip)]
    pub references: Vec<bystrex_core::migrate_reference::ReferenceRecord>,
    /// Checklist lines about user groups.
    #[serde(skip)]
    pub group_notes: Vec<String>,
    /// Audit of the previous site: the caller writes a checklist to `MIGRATION.md`.
    #[serde(skip)]
    pub audit: bystrex_core::migrate_audit::AuditRecord,
    /// Code from `/local/`: the caller writes it to `legacy/` and migrates it with `bystrex migrate template`.
    #[serde(skip)]
    pub code: Vec<bystrex_core::migrate_code::CodeRecord>,
    #[serde(skip)]
    code_bytes: usize,
}

impl ImportReport {
    pub(crate) fn error(&mut self, message: String) {
        self.error_count += 1;
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(message);
        }
    }

    pub(crate) fn count(&mut self, kind: &'static str, created: bool) {
        let entry = self.counts.entry(kind).or_default();
        if created {
            entry.created += 1;
        } else {
            entry.updated += 1;
        }
    }
}

/// What the import migrates besides the core.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// The "Catalog" module is enabled: price types, warehouses, offers, prices and stock
    /// are written to the database. If disabled, these records go to "not migrated".
    pub catalog: bool,
    /// Element and section codes in records are a base derived from the name (1C exchange):
    /// the database picks a free code, and a previous code with a suffix is kept.
    /// If disabled, the record's code is used as is.
    pub exchange_codes: bool,
}

/// Imports a stream of records. An error in a single record goes to the report
/// and does not stop the import; a database error does.
pub async fn run<I>(db: &Db, records: I) -> Result<ImportReport, DbError>
where
    I: Iterator<Item = Result<Record, CoreError>>,
{
    run_with(db, records, Options::default()).await
}

/// [`run`] with modules from `options`.
pub async fn run_with<I>(db: &Db, records: I, options: Options) -> Result<ImportReport, DbError>
where
    I: Iterator<Item = Result<Record, CoreError>>,
{
    if options.catalog {
        crate::catalog::ensure(db).await?;
    }
    let mut report = ImportReport::default();
    let mut iblock_ids = HashMap::new();
    let mut lookups = Lookups::default();
    let mut batch = Vec::with_capacity(BATCH);
    for record in records {
        match record {
            Ok(record) => batch.push(record),
            Err(e) => report.error(e.to_string()),
        }
        if batch.len() >= BATCH {
            let batch = std::mem::take(&mut batch);
            apply_batch(
                db,
                batch,
                &mut iblock_ids,
                &mut lookups,
                &mut report,
                options,
            )
            .await?;
        }
    }
    if !batch.is_empty() {
        apply_batch(
            db,
            batch,
            &mut iblock_ids,
            &mut lookups,
            &mut report,
            options,
        )
        .await?;
    }
    Ok(report)
}

async fn apply_batch(
    db: &Db,
    batch: Vec<Record>,
    iblock_ids: &mut HashMap<String, i64>,
    lookups: &mut Lookups,
    report: &mut ImportReport,
    options: Options,
) -> Result<(), DbError> {
    let now = db.now_modifier();
    let mut tx = db.write().begin().await?;
    lookups.known.load(&mut tx, &batch, iblock_ids).await?;
    let mut pending = Vec::new();
    for record in batch {
        // Prices and stock accumulate; a record of another kind may create their
        // element or price type, so the accumulated ones are written first.
        match record {
            Record::Price(r) if options.catalog => {
                pending.push(catalog_bulk::Item::Price(r));
                continue;
            }
            Record::Stock(r) if options.catalog => {
                pending.push(catalog_bulk::Item::Stock(r));
                continue;
            }
            _ => catalog_bulk::flush(&mut tx, &mut pending, iblock_ids, lookups, report).await?,
        }
        let record = if options.catalog {
            match catalog::apply(&mut tx, record, iblock_ids, lookups, &now, report, options)
                .await?
            {
                Some(other) => other,
                None => continue,
            }
        } else {
            record
        };
        match record {
            // The infoblock code becomes the schema file name, so only a symbolic code is accepted.
            Record::Iblock(header) if !bystrex_core::schema::is_code(&header.code) => {
                report.error(format!(
                    "infoblock \"{}\": the code must consist of ASCII letters, digits and _",
                    header.code
                ));
            }
            Record::Iblock(header) => {
                match ensure_iblock(&mut tx, &header, iblock_ids).await? {
                    Ok(created) => report.count("iblock", created),
                    Err(why) => report.error(format!("infoblock {}: {why}", header.code)),
                }
                report.iblocks.push(header);
            }
            Record::Property(property) => report.properties.push(property),
            Record::Section(section) => {
                lookups.sections_changed();
                match put_section(&mut tx, &section, iblock_ids, &now, options).await? {
                    Ok(created) => report.count("section", created),
                    Err(why) => report.error(format!("section {}: {why}", section.xml_id)),
                }
            }
            Record::Element(element) => {
                match put_element(&mut tx, &element, iblock_ids, lookups, &now, options).await? {
                    Ok(created) => report.count("element", created),
                    Err(why) => report.error(format!("element {}: {why}", element.xml_id)),
                }
            }
            Record::Page(page) => report.pages.push(page),
            Record::Area(area) => report.areas.push(area),
            Record::Folder(folder) => report.folders.push(folder),
            Record::Menu(menu) => report.menus.push(menu),
            Record::Form(form) => report.forms.push(form),
            Record::Site(site) => report.sites.push(site),
            Record::Audit(audit) => {
                report.count("audit", true);
                report.audit.merge(audit);
            }
            Record::Code(code) => {
                use bystrex_core::migrate_code::MAX_TOTAL;
                if report.code_bytes + code.text.len() > MAX_TOTAL {
                    report.error(format!(
                        "code {}: the total code is larger than 64 MB",
                        code.path.escape_debug()
                    ));
                } else {
                    report.code_bytes += code.text.len();
                    report.code.push(code);
                }
            }
            Record::Redirect(redirect) => {
                let created = put_redirect(&mut tx, &redirect).await?;
                report.count("redirect", created);
            }
            Record::Group(r) => match group::put(&mut tx, &r, &mut report.group_notes).await? {
                Ok(created) => report.count("group", created),
                Err(why) => report.error(format!("group {}: {why}", r.id)),
            },
            Record::IblockRights(r) => {
                let notes = &mut report.group_notes;
                match group::put_iblock_rights(&mut tx, &r, iblock_ids, notes).await? {
                    Ok(created) => report.count("iblock_rights", created),
                    Err(why) => report.error(format!("infoblock rights: {why}")),
                }
            }
            Record::MailType(r) => match mail::put_type(&mut tx, &r).await? {
                Ok(created) => report.count("mail_type", created),
                Err(why) => report.error(format!("event type {}: {why}", r.code.escape_debug())),
            },
            Record::MailTemplate(r) => {
                let mut notes = std::mem::take(&mut report.mail_notes);
                let put = mail::put_template(&mut tx, &r, &mut notes).await;
                report.mail_notes = notes;
                match put? {
                    Ok(created) => report.count("mail_template", created),
                    Err(why) => {
                        report.error(format!("mail template {}: {why}", r.xml_id.escape_debug()))
                    }
                }
            }
            Record::Reference(r) => match r.problems().first() {
                Some(why) => {
                    report.error(format!("reference table {}: {why}", r.code.escape_debug()))
                }
                None => report.references.push(r),
            },
            Record::ReferenceItem(r) => match reference::put_item(&mut tx, &r).await? {
                Ok(created) => report.count("reference_item", created),
                Err(why) => report.error(format!(
                    "reference table record {}: {why}",
                    r.xml_id.escape_debug()
                )),
            },
            Record::Media(media) => match put_media(&mut tx, &media).await? {
                Ok(created) => report.count("media", created),
                Err(why) => report.error(format!("file {}: {why}", media.id)),
            },
            // The file was already downloaded to data/upload/ when fetching the export.
            Record::File(_) => report.count("file", true),
            Record::Delete(target) => {
                lookups.sections_changed();
                lookups.known.forget();
                match delete::apply(&mut tx, &target, iblock_ids).await? {
                    Ok(true) => report.count("delete", true),
                    Ok(false) => {}
                    Err(why) => report.error(format!("deletion {}: {why}", target.xml_id)),
                }
            }
            Record::Unsupported(kind) => *report.skipped.entry(kind).or_default() += 1,
            Record::PriceType(_)
            | Record::Store(_)
            | Record::Offer(_)
            | Record::Price(_)
            | Record::Stock(_) => {
                let kind = record_kind(&record);
                *report
                    .skipped
                    .entry(format!("{kind} (the catalog module is off)"))
                    .or_default() += 1;
            }
        }
    }
    catalog_bulk::flush(&mut tx, &mut pending, iblock_ids, lookups, report).await?;
    tx.commit().await?;
    Ok(())
}

/// The outer `Result` is a database error, the inner one the reason the record was skipped.
pub(super) type Put = Result<Result<bool, String>, DbError>;

fn record_kind(record: &Record) -> &'static str {
    match record {
        Record::PriceType(_) => "price_type",
        Record::Store(_) => "store",
        Record::Offer(_) => "offer",
        Record::Price(_) => "price",
        Record::Stock(_) => "stock",
        _ => "record",
    }
}
