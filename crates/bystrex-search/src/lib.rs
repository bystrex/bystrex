//! Bystrex search on Tantivy: full-text search and a faceted filter over any infoblock.
//!
//! The index is derived data: the database stays the source of truth, and the index
//! is rebuilt from it in full (`bystrex reindex`) or after an import.

pub mod doc;
mod error;
mod fields;
mod fulltext;
mod index;
mod layout;
mod list;
mod order;
pub mod query;
mod scope;
mod stem;
mod suggest;
mod words;

pub use doc::{now, DocKind, IndexDoc};
pub use error::SearchError;
pub use fulltext::{Hit, SearchRequest, SearchResult};
pub use index::{default_dir, SearchIndex};
pub use layout::guess_layout;
pub use list::{Facet, FacetValue, ListQuery, ListResult};
pub use scope::{Scope, SearchFilter};
pub use stem::{is_stop, stem, stems};
pub use suggest::{SuggestRequest, Suggestion};
pub use words::{text_stems, word_stems};
