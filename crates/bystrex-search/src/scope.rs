//! Full-text search restrictions: where to search (pages, infoblocks),
//! tags and change dates — `arrFILTER`, `where`, `tags`, `from`/`to`
//! of the search component.

use std::ops::Bound;

use tantivy::query::{BooleanQuery, Occur, Query, RangeQuery, TermQuery};
use tantivy::schema::IndexRecordOption;
use tantivy::Term;

use crate::doc::DocKind;
use crate::fields::Fields;

/// Where to search. `None` in [`SearchFilter::scope`] means everywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    /// Site pages.
    pub pages: bool,
    /// Elements of these infoblocks (codes).
    pub iblocks: Vec<String>,
}

/// Extra search conditions; no restrictions by default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    pub scope: Option<Scope>,
    /// The document has all these tags; case does not matter.
    pub tags: Vec<String>,
    /// Change date no earlier than this, Unix seconds.
    pub changed_from: Option<i64>,
    /// Change date no later than this, Unix seconds.
    pub changed_to: Option<i64>,
}

impl SearchFilter {
    /// No restrictions except tags: with tags alone, search runs without words.
    pub fn has_tags(&self) -> bool {
        self.tags.iter().any(|t| !t.trim().is_empty())
    }

    /// Filter conditions for the query.
    pub(crate) fn clauses(&self, f: &Fields) -> Vec<(Occur, Box<dyn Query>)> {
        let term = |term: Term| -> Box<dyn Query> {
            Box::new(TermQuery::new(term, IndexRecordOption::Basic))
        };
        let mut out: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        if let Some(scope) = &self.scope {
            let mut any: Vec<(Occur, Box<dyn Query>)> = Vec::new();
            if scope.pages {
                any.push((
                    Occur::Should,
                    term(Term::from_field_text(f.kind, DocKind::Page.as_str())),
                ));
            }
            for code in &scope.iblocks {
                let element = BooleanQuery::new(vec![
                    (
                        Occur::Must,
                        term(Term::from_field_text(f.kind, DocKind::Element.as_str())),
                    ),
                    (Occur::Must, term(Term::from_field_text(f.iblock, code))),
                ]);
                any.push((Occur::Should, Box::new(element)));
            }
            // An empty scope finds nothing.
            any.push((Occur::Should, term(Term::from_field_text(f.kind, ""))));
            out.push((Occur::Must, Box::new(BooleanQuery::new(any))));
        }
        for tag in self.tags.iter().map(|t| bystrex_core::tags::key(t)) {
            if !tag.is_empty() {
                out.push((Occur::Must, term(Term::from_field_text(f.tag_keys, &tag))));
            }
        }
        if self.changed_from.is_some() || self.changed_to.is_some() {
            let bound = |v: Option<i64>| {
                v.map_or(Bound::Unbounded, |v| {
                    Bound::Included(Term::from_field_i64(f.changed, v))
                })
            };
            out.push((
                Occur::Must,
                Box::new(RangeQuery::new(
                    bound(self.changed_from),
                    bound(self.changed_to),
                )),
            ));
        }
        out
    }
}
