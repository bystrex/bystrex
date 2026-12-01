//! Importing a file into a project: records go to the database, schema and pages to project files.

use std::path::{Path, PathBuf};

use bystrex_core::migrate::{ConvertedPage, Manifest, PageConvert, PageRecord, Reader};
use bystrex_core::schema::PropertySchema;
use bystrex_core::{scaffold, Project};

use crate::error::DbError;
use crate::iblocks;
use crate::import::{self, ImportReport};
use crate::pool::Db;

/// Result of importing a file into a project.
#[derive(Debug)]
pub struct Outcome {
    pub manifest: Manifest,
    pub report: ImportReport,
    /// Written `schema/*.auto.toml` files.
    pub schema_files: Vec<PathBuf>,
    /// Created page files.
    pub pages_written: Vec<PathBuf>,
    /// Pages that were already in the project and stayed as they are.
    pub pages_kept: usize,
    /// Notes from translating PHP pages: the page address and what was not migrated.
    pub page_notes: Vec<(String, Vec<String>)>,
    /// Copies of the previous site's code in `legacy/local/…`, from the project root.
    pub code_written: Vec<PathBuf>,
    /// Created include area files in `areas/`.
    pub areas_written: Vec<PathBuf>,
    /// Menu migration: written files and checklist lines.
    pub menus: bystrex_core::migrate_menu::Written,
    /// Web form migration: written files and checklist lines.
    pub forms: bystrex_core::migrate_form::Written,
    /// Site migration into `bystrex.toml`.
    pub sites: bystrex_core::migrate_site::Written,
}

/// Page body: the record's `php` goes through translation, otherwise `html` as is.
fn converted(
    page: &mut PageRecord,
    convert: Option<PageConvert>,
) -> Result<Option<ConvertedPage>, String> {
    let Some(php) = page.php.take() else {
        return Ok(None);
    };
    let convert = convert.ok_or("a page in PHP: this import does not convert PHP")?;
    let done = convert(&php)?;
    // Explicit record values take precedence over those found in the page code.
    page.title = page.title.take().or_else(|| done.title.clone());
    page.description = page.description.take().or_else(|| done.description.clone());
    for (name, value) in &done.properties {
        page.properties
            .entry(name.clone())
            .or_insert_with(|| value.clone());
    }
    Ok(Some(done))
}

/// Imports records into the database and the project schema: project schema → database, records →
/// database, properties from records → `schema/<code>.auto.toml`, address recomputation.
/// The 1C exchange and migration take the same path.
pub async fn import_records<I>(
    db: &Db,
    root: &Path,
    records: I,
    options: import::Options,
) -> Result<(ImportReport, Vec<PathBuf>), DbError>
where
    I: Iterator<Item = Result<bystrex_core::migrate::Record, bystrex_core::CoreError>>,
{
    let (project, _) = Project::load_lenient(root);
    let sites = project.config.site_dirs();
    iblocks::sync(db, &project.iblocks, &sites, &[]).await?;
    let mut report = import::run_with(db, records, options).await?;
    let mut schema_files = Vec::new();
    // Reference tables go before infoblocks: infoblock properties refer to them.
    for reference in std::mem::take(&mut report.references) {
        let file = format!("{}.auto.toml", reference.code);
        let created = !root.join("schema").join(file).exists();
        match scaffold::write_auto_reference(root, &reference.schema()) {
            Ok(path) => {
                report.count("reference", created);
                schema_files.push(path);
            }
            Err(e) => report.error(e.to_string()),
        }
    }
    for header in &report.iblocks {
        let properties: Vec<PropertySchema> = report
            .properties
            .iter()
            .filter(|p| p.iblock == header.code)
            .map(|p| p.property.clone())
            .collect();
        schema_files.push(scaffold::write_auto_schema(root, header, &properties)?);
    }
    resync(db, root).await?;
    Ok((report, schema_files))
}

/// The schema on disk changed: rereads it and recomputes addresses of all
/// infoblocks, since the import may have added records to any of them.
async fn resync(db: &Db, root: &Path) -> Result<(), DbError> {
    let (project, _) = Project::load_lenient(root);
    let sites = project.config.site_dirs();
    let force: Vec<String> = project
        .iblocks
        .iter()
        .map(|i| i.code().to_owned())
        .collect();
    iblocks::sync(db, &project.iblocks, &sites, &force).await
}

/// Imports an open-format file (`.json` or `.ndjson`) into the project `root`.
///
/// Order: project schema → database, records → database, schema from the file →
/// `schema/<code>.auto.toml`, pages → `pages/`, then address recomputation by masks.
/// A rerun is safe: records are updated by `xml_id`, and page files
/// that already exist are not overwritten. `convert` translates pages
/// that came as source PHP (`php` instead of `html`).
pub async fn import_file(
    db: &Db,
    root: &Path,
    file: &Path,
    convert: Option<PageConvert>,
) -> Result<Outcome, DbError> {
    let reader = Reader::open(file)?;
    let manifest = reader.manifest.clone();
    let options = import::Options {
        catalog: Project::load_lenient(root).0.config.modules.catalog,
        exchange_codes: false,
    };
    let (mut report, schema_files) = import_records(db, root, reader, options).await?;

    let mut pages_written = Vec::new();
    let mut pages_kept = 0;
    let mut page_notes = Vec::new();
    for mut page in std::mem::take(&mut report.pages) {
        let done = match converted(&mut page, convert) {
            Ok(done) => done,
            Err(e) => {
                report.error(format!("page {}: {e}", page.path));
                continue;
            }
        };
        let body = done.as_ref().map(|d| d.body.as_str());
        match scaffold::write_page(root, &page, body) {
            Ok(Some(path)) => {
                report.count("page", true);
                pages_written.push(path);
                if let Some(done) = done.filter(|d| !d.notes.is_empty()) {
                    page_notes.push((page.path.clone(), done.notes));
                }
            }
            Ok(None) => pages_kept += 1,
            Err(e) => report.error(format!("page {}: {e}", page.path)),
        }
    }

    let areas_written = write_areas(root, &mut report, convert, &mut page_notes);
    for folder in std::mem::take(&mut report.folders) {
        match bystrex_core::page_dirs::write(root, &folder) {
            Ok(Some(_)) => report.count("folder", true),
            Ok(None) => report.count("folder", false),
            Err(e) => report.error(e.to_string()),
        }
    }

    let sites = bystrex_core::migrate_site::write(root, std::mem::take(&mut report.sites));
    for _ in 0..sites.sites {
        report.count("site", false);
    }
    for error in &sites.errors {
        report.error(error.clone());
    }
    let menus = bystrex_core::migrate_menu::write(root, std::mem::take(&mut report.menus));
    for _ in &menus.files {
        report.count("menu", true);
    }
    for error in &menus.errors {
        report.error(error.clone());
    }
    let forms = bystrex_core::migrate_form::write(root, std::mem::take(&mut report.forms));
    for _ in &forms.files {
        report.count("form", true);
    }
    for error in &forms.errors {
        report.error(error.clone());
    }

    let mut code_written = Vec::new();
    for code in std::mem::take(&mut report.code) {
        match bystrex_core::migrate_code::write(root, &code) {
            Ok((path, created)) => {
                report.count("code", created);
                code_written.push(path);
            }
            Err(e) => report.error(e.to_string()),
        }
    }

    if !pages_written.is_empty() {
        resync(db, root).await?;
    }

    Ok(Outcome {
        manifest,
        report,
        schema_files,
        pages_written,
        pages_kept,
        page_notes,
        code_written,
        areas_written,
        menus,
        forms,
        sites,
    })
}

/// Include areas → `areas/`: PHP goes through translation, notes are attached to pages.
fn write_areas(
    root: &Path,
    report: &mut ImportReport,
    convert: Option<PageConvert>,
    notes: &mut Vec<(String, Vec<String>)>,
) -> Vec<PathBuf> {
    let mut written = Vec::new();
    for area in std::mem::take(&mut report.areas) {
        let done = match (&area.php, convert) {
            (Some(php), Some(convert)) => match convert(php) {
                Ok(done) => Some(done),
                Err(e) => {
                    report.error(format!("area {}: {e}", area.path.escape_debug()));
                    continue;
                }
            },
            (Some(_), None) => {
                report.error(format!(
                    "area {}: this import does not convert PHP",
                    area.path.escape_debug()
                ));
                continue;
            }
            (None, _) => None,
        };
        let body = done.as_ref().map(|d| d.body.as_str());
        match bystrex_core::areas::write(root, &area, body) {
            Ok(Some(path)) => {
                report.count("area", true);
                written.push(path);
                if let Some(done) = done.filter(|d| !d.notes.is_empty()) {
                    notes.push((area.path.clone(), done.notes));
                }
            }
            Ok(None) => report.count("area", false),
            Err(e) => report.error(e.to_string()),
        }
    }
    written
}
