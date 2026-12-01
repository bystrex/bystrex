//! Opening the index and writing documents.

use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use bystrex_core::filter::{number_values, value_keys};
use bystrex_core::schema::IblockSchema;
use serde::{Deserialize, Serialize};
use tantivy::query::{BooleanQuery, Occur, Query, RangeQuery, TermQuery};
use tantivy::schema::{IndexRecordOption, Schema};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::doc::{strip_html, DocKind, IndexDoc};
use crate::error::SearchError;
use crate::fields::{self, FacetDef, Fields, SEP};

const META: &str = "bystrex.json";
/// Index writer memory; one thread, since writes are rare and whole.
const WRITER_MEMORY: usize = 50_000_000;
/// How many characters of document text are stored in the index (for result snippets).
const MAX_TEXT: usize = 20_000;

#[derive(Serialize, Deserialize)]
struct Meta {
    fingerprint: String,
}

/// The site search index.
pub struct SearchIndex {
    index: Index,
    pub(crate) reader: IndexReader,
    pub(crate) fields: Fields,
    fingerprint: String,
    /// The index has one writer: rebuilds and point edits take turns.
    writing: Mutex<()>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> SearchError + '_ {
    move |source| SearchError::Io {
        path: path.to_path_buf(),
        source,
    }
}

impl SearchIndex {
    /// Opens the index in a directory. If the filter schema changed or there is no index,
    /// creates an empty one; a second value of `true` means it must be filled from the database.
    pub fn open(dir: &Path, iblocks: &[IblockSchema]) -> Result<(Self, bool), SearchError> {
        let (schema, fields, fingerprint) = fields::build(iblocks);
        let meta_path = dir.join(META);
        let same = std::fs::read_to_string(&meta_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Meta>(&text).ok())
            .is_some_and(|meta| meta.fingerprint == fingerprint);
        if same {
            if let Ok(index) = Index::open_in_dir(dir) {
                return Ok((Self::wrap(index, fields, fingerprint)?, false));
            }
        }
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(io(dir))?;
        }
        std::fs::create_dir_all(dir).map_err(io(dir))?;
        let index = Index::create_in_dir(dir, schema)?;
        let meta = serde_json::to_string(&Meta {
            fingerprint: fingerprint.clone(),
        })?;
        std::fs::write(&meta_path, meta).map_err(io(&meta_path))?;
        Ok((Self::wrap(index, fields, fingerprint)?, true))
    }

    /// In-memory index, for `bystrex check` and tests.
    pub fn in_memory(iblocks: &[IblockSchema]) -> Result<Self, SearchError> {
        let (schema, fields, fingerprint) = fields::build(iblocks);
        Self::wrap(Index::create_in_ram(schema), fields, fingerprint)
    }

    fn wrap(index: Index, fields: Fields, fingerprint: String) -> Result<Self, SearchError> {
        fields::register(index.tokenizers());
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()?;
        Ok(Self {
            index,
            reader,
            fields,
            fingerprint,
            writing: Mutex::new(()),
        })
    }

    /// Filter schema fingerprint: if it is the same, the index need not be rebuilt.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The fingerprint this schema will produce.
    pub fn fingerprint_for(iblocks: &[IblockSchema]) -> String {
        fields::build(iblocks).2
    }

    pub fn schema(&self) -> Schema {
        self.index.schema()
    }

    fn writer(&self) -> Result<(MutexGuard<'_, ()>, IndexWriter), SearchError> {
        let guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        Ok((guard, self.index.writer_with_num_threads(1, WRITER_MEMORY)?))
    }

    fn commit(&self, mut writer: IndexWriter) -> Result<(), SearchError> {
        writer.commit()?;
        writer.wait_merging_threads()?;
        self.reader.reload()?;
        Ok(())
    }

    /// Replaces the whole index content. Returns the number of documents.
    /// A source error cancels the rebuild and the index stays as it was.
    pub fn rebuild<I>(&self, docs: I) -> Result<usize, SearchError>
    where
        I: IntoIterator<Item = Result<IndexDoc, SearchError>>,
    {
        let (_guard, writer) = self.writer()?;
        writer.delete_all_documents()?;
        let mut count = 0;
        for doc in docs {
            // Without a commit the writer discards changes on drop.
            writer.add_document(self.document(&doc?))?;
            count += 1;
        }
        self.commit(writer)?;
        Ok(count)
    }

    /// Replaces documents of one kind (for example, pages after file edits).
    pub fn replace_kind<I>(&self, kind: DocKind, docs: I) -> Result<usize, SearchError>
    where
        I: IntoIterator<Item = IndexDoc>,
    {
        let (_guard, writer) = self.writer()?;
        writer.delete_term(Term::from_field_text(self.fields.kind, kind.as_str()));
        let mut count = 0;
        for doc in docs.into_iter().filter(|d| d.kind == kind) {
            writer.add_document(self.document(&doc))?;
            count += 1;
        }
        self.commit(writer)?;
        Ok(count)
    }

    /// Replaces one element after a database write: `None` means the element was
    /// deleted or is inactive, and it is removed from the index.
    pub fn put_element(&self, id: i64, doc: Option<&IndexDoc>) -> Result<(), SearchError> {
        let (_guard, writer) = self.writer()?;
        let term = |term: Term| -> (Occur, Box<dyn Query>) {
            (
                Occur::Must,
                Box::new(TermQuery::new(term, IndexRecordOption::Basic)),
            )
        };
        writer.delete_query(Box::new(BooleanQuery::new(vec![
            term(Term::from_field_text(
                self.fields.kind,
                DocKind::Element.as_str(),
            )),
            term(Term::from_field_i64(self.fields.id, id)),
        ])))?;
        if let Some(doc) = doc.filter(|d| d.kind == DocKind::Element && d.id == id) {
            writer.add_document(self.document(doc))?;
        }
        self.commit(writer)
    }

    /// The "element is active at `now`" condition by start and end dates.
    pub(crate) fn active_at(&self, now: i64) -> Box<dyn Query> {
        let f = &self.fields;
        let range = |field, lower: Option<i64>, upper: Option<i64>| -> (Occur, Box<dyn Query>) {
            (
                Occur::Must,
                Box::new(RangeQuery::new(
                    lower.map_or(Bound::Unbounded, |v| {
                        Bound::Included(Term::from_field_i64(field, v))
                    }),
                    upper.map_or(Bound::Unbounded, |v| {
                        Bound::Included(Term::from_field_i64(field, v))
                    }),
                )),
            )
        };
        Box::new(BooleanQuery::new(vec![
            range(f.active_from, None, Some(now)),
            range(f.active_to, Some(now), None),
        ]))
    }

    fn document(&self, d: &IndexDoc) -> TantivyDocument {
        let f = &self.fields;
        let mut text = strip_html(&d.text);
        if text.len() > MAX_TEXT {
            let mut end = MAX_TEXT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        let mut out = doc!(
            f.id => d.id,
            f.kind => d.kind.as_str(),
            f.iblock => d.iblock.as_str(),
            f.sort => d.sort,
            f.date => d.date,
            f.active_from => if d.date == 0 { i64::MIN } else { d.date },
            f.active_to => if d.until == 0 { i64::MAX } else { d.until },
            f.title => d.title.as_str(),
            f.raw => format!("{}\n{text}", d.title),
            f.title_raw => d.title.as_str(),
            f.body => text,
            f.changed => d.changed,
        );
        for tag in &d.tags {
            out.add_text(f.tags, tag);
            out.add_text(f.tag_keys, bystrex_core::tags::key(tag));
        }
        for section in &d.sections {
            out.add_i64(f.sections, *section);
        }
        if let Some(url) = &d.url {
            out.add_text(f.url, url);
            out.add_text(f.linked, "1");
        }
        for def in f.facets.get(&d.iblock).into_iter().flatten() {
            add_facet(&mut out, def, d);
        }
        out
    }
}

fn add_facet(out: &mut TantivyDocument, def: &FacetDef, d: &IndexDoc) {
    let Some(value) = d.props.get(&def.code) else {
        return;
    };
    match def.kind {
        bystrex_core::filter::FacetKind::Values => {
            let property = bystrex_core::schema::PropertySchema {
                code: def.code.clone(),
                name: def.name.clone(),
                kind: def.property_type,
                multiple: true,
                required: false,
                filterable: true,
                sortable: false,
                reference: None,
                values: Vec::new(),
                value_xml_ids: Default::default(),
                value_ids: Default::default(),
                legacy_id: None,
            };
            for (key, label) in value_keys(&property, value) {
                out.add_text(def.field, format!("{key}{SEP}{label}"));
            }
        }
        bystrex_core::filter::FacetKind::Range => {
            for number in number_values(value) {
                out.add_f64(def.field, number);
            }
        }
    }
}

/// The project's index directory.
pub fn default_dir(root: &Path) -> PathBuf {
    root.join("data").join("index")
}
