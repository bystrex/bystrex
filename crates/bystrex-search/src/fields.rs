//! Index schema: common fields and one field per filter property.

use std::collections::HashMap;

use bystrex_core::filter::{facet_kind, FacetKind};
use bystrex_core::schema::{IblockSchema, PropertyType};
use tantivy::schema::{
    Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, FAST, INDEXED, STORED, STRING,
};
use tantivy::tokenizer::{TextAnalyzer, TokenizerManager};

use crate::words::{RawTokenizer, StemTokenizer};

/// Index layout version: when it changes, the index is rebuilt.
const LAYOUT: u32 = 5;
/// Word stems, for word search.
const STEMS: &str = "bx_stems";
/// Whole words, for quoted phrases.
const RAW: &str = "bx_raw";
/// Separator between the value key and its label in a filter field.
pub(crate) const SEP: char = '\u{1f}';

#[derive(Debug, Clone)]
pub(crate) struct FacetDef {
    pub code: String,
    pub name: String,
    pub kind: FacetKind,
    pub property_type: PropertyType,
    pub field: Field,
    pub field_name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Fields {
    pub id: Field,
    pub kind: Field,
    pub iblock: Field,
    pub sections: Field,
    pub sort: Field,
    pub date: Field,
    /// Activity: start (`i64::MIN` if not set) and end (`i64::MAX`).
    pub active_from: Field,
    pub active_to: Field,
    pub title: Field,
    pub body: Field,
    /// Title and text as whole words, for phrases.
    pub raw: Field,
    /// Title as whole words, for search suggestions.
    pub title_raw: Field,
    pub url: Field,
    pub linked: Field,
    /// Change date: date filter, `how=d` sorting, output.
    pub changed: Field,
    /// Tags as written, for output.
    pub tags: Field,
    /// Case-insensitive tags, for the `tags=` filter.
    pub tag_keys: Field,
    /// Infoblock code → facets in schema property order.
    pub facets: HashMap<String, Vec<FacetDef>>,
}

/// Registers the text field tokenizers.
pub(crate) fn register(tokenizers: &TokenizerManager) {
    tokenizers.register(STEMS, TextAnalyzer::from(StemTokenizer));
    tokenizers.register(RAW, TextAnalyzer::from(RawTokenizer));
}

fn field_name(iblock: &str, code: &str) -> String {
    format!("p__{iblock}__{code}")
}

/// Index schema and its fingerprint: a different fingerprint recreates the index.
pub(crate) fn build(iblocks: &[IblockSchema]) -> (Schema, Fields, String) {
    let mut b = Schema::builder();
    let text = |tokenizer| {
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(tokenizer)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
    };
    let id = b.add_i64_field("id", INDEXED | FAST | STORED);
    let kind = b.add_text_field("kind", STRING | STORED);
    let iblock = b.add_text_field("iblock", STRING | STORED);
    let sections = b.add_i64_field("sections", INDEXED);
    let sort = b.add_i64_field("sort", FAST);
    let date = b.add_i64_field("date", FAST);
    let active_from = b.add_i64_field("active_from", INDEXED);
    let active_to = b.add_i64_field("active_to", INDEXED);
    let title = b.add_text_field("title", text(STEMS).set_stored());
    let body = b.add_text_field("body", text(STEMS).set_stored());
    let raw = b.add_text_field("raw", text(RAW));
    let title_raw = b.add_text_field("title_raw", text(RAW));
    let url = b.add_text_field("url", STORED);
    let linked = b.add_text_field("linked", STRING);
    let changed = b.add_i64_field("changed", INDEXED | FAST | STORED);
    let tags = b.add_text_field("tags", STORED);
    let tag_keys = b.add_text_field("tag_keys", STRING);

    let mut fingerprint = format!("layout={LAYOUT}");
    let mut facets = HashMap::new();
    for schema in iblocks {
        let mut defs = Vec::new();
        for property in schema.properties.iter().filter(|p| p.filterable) {
            let Some(kind) = facet_kind(property) else {
                continue;
            };
            let name = field_name(schema.code(), &property.code);
            let field = match kind {
                FacetKind::Values => b.add_text_field(&name, STRING | FAST),
                FacetKind::Range => b.add_f64_field(&name, INDEXED | FAST),
            };
            fingerprint.push_str(&format!(";{name}:{kind:?}"));
            defs.push(FacetDef {
                code: property.code.clone(),
                name: property.name.clone(),
                kind,
                property_type: property.kind,
                field,
                field_name: name,
            });
        }
        facets.insert(schema.code().to_owned(), defs);
    }
    let fields = Fields {
        id,
        kind,
        iblock,
        sections,
        sort,
        date,
        active_from,
        active_to,
        title,
        body,
        raw,
        title_raw,
        url,
        linked,
        changed,
        tags,
        tag_keys,
        facets,
    };
    (b.build(), fields, fingerprint)
}
