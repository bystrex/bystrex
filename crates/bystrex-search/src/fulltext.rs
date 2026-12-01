//! Site full-text search: elements and pages that have a URL.

use serde::Serialize;
use tantivy::collector::{Count, TopDocs};
use tantivy::query::{
    AllQuery, BooleanQuery, BoostQuery, Occur, PhraseQuery, Query, RegexQuery, TermQuery,
};
use tantivy::schema::{IndexRecordOption, Value};
use tantivy::snippet::SnippetGenerator;
use tantivy::{DocAddress, Order, TantivyDocument, Term};

use crate::doc::DocKind;
use crate::error::SearchError;
use crate::index::SearchIndex;
use crate::query::{parse, Expr, QueryError};
use crate::scope::SearchFilter;

/// Length of a text snippet in results, in characters.
const SNIPPET_CHARS: usize = 250;
/// A title in results is not cut below this length, in characters.
const TITLE_CHARS: usize = 1000;
/// A match in the title weighs more than one in the text.
const TITLE_BOOST: f32 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub kind: DocKind,
    /// Infoblock code; empty for pages.
    pub iblock: String,
    pub id: i64,
    pub title: String,
    pub url: String,
    /// Text snippet with found words in `<b>`; the HTML is safe.
    pub snippet: String,
    /// Title with found words in `<b>`; the HTML is safe.
    pub title_html: String,
    /// Change date, Unix seconds; 0 means not set.
    pub changed: i64,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchResult {
    pub hits: Vec<Hit>,
    pub total: u64,
    /// Query parse error, shown instead of results.
    pub error: Option<QueryError>,
}

/// A site search query.
#[derive(Debug, Clone, Copy)]
pub struct SearchRequest<'a> {
    pub text: &'a str,
    pub offset: usize,
    pub limit: usize,
    /// Search time (Unix seconds): elements outside their activity dates are not found.
    pub now: i64,
    /// Newest first (`how=d`); otherwise by relevance.
    pub by_date: bool,
    pub filter: &'a SearchFilter,
}

impl SearchIndex {
    /// Searches by the query's boolean expression: words by stems, phrases as a whole.
    pub fn search(&self, req: &SearchRequest<'_>) -> Result<SearchResult, SearchError> {
        let empty = |error| SearchResult {
            hits: Vec::new(),
            total: 0,
            error,
        };
        let tags_only = req.text.trim().is_empty();
        if (tags_only && !req.filter.has_tags()) || req.limit == 0 {
            return Ok(empty(None));
        }
        let expr = match tags_only {
            true => Expr::All,
            false => match parse(req.text).0 {
                Ok(expr) => expr,
                Err(error) => return Ok(empty(Some(error))),
            },
        };
        let f = &self.fields;
        let linked: Box<dyn Query> = Box::new(TermQuery::new(
            Term::from_field_text(f.linked, "1"),
            IndexRecordOption::Basic,
        ));
        let mut clauses = vec![
            (Occur::Must, self.expr_query(&expr)?),
            (Occur::Must, linked),
            (Occur::Must, self.active_at(req.now)),
        ];
        clauses.extend(req.filter.clauses(f));
        let query = BooleanQuery::new(clauses);

        let searcher = self.reader.searcher();
        let top = TopDocs::with_limit(req.limit).and_offset(req.offset);
        let (addresses, total): (Vec<DocAddress>, usize) = if req.by_date {
            let (top, total) = searcher.search(
                &query,
                &(
                    top.order_by_fast_field::<i64>("changed", Order::Desc),
                    Count,
                ),
            )?;
            (top.into_iter().map(|(_, a)| a).collect(), total)
        } else {
            let (top, total) = searcher.search(&query, &(top.order_by_score(), Count))?;
            (top.into_iter().map(|(_, a)| a).collect(), total)
        };
        let mut snippets = SnippetGenerator::create(&searcher, &query, f.body)?;
        snippets.set_max_num_chars(SNIPPET_CHARS);
        let mut titles = SnippetGenerator::create(&searcher, &query, f.title)?;
        titles.set_max_num_chars(TITLE_CHARS);

        let mut hits = Vec::with_capacity(addresses.len());
        for address in addresses {
            let doc: TantivyDocument = searcher.doc(address)?;
            let text = |field| {
                doc.get_first(field)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned()
            };
            let Some(kind) = DocKind::parse(&text(f.kind)) else {
                continue;
            };
            let title = text(f.title);
            let title_html = mark_title(&title, &titles.snippet_from_doc(&doc));
            hits.push(Hit {
                kind,
                iblock: text(f.iblock),
                id: doc.get_first(f.id).and_then(|v| v.as_i64()).unwrap_or(0),
                title,
                url: text(f.url),
                snippet: snippets.snippet_from_doc(&doc).to_html(),
                title_html,
                changed: doc
                    .get_first(f.changed)
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0),
                tags: doc
                    .get_all(f.tags)
                    .filter_map(|v| v.as_str())
                    .map(str::to_owned)
                    .collect(),
            });
        }
        Ok(SearchResult {
            hits,
            total: total as u64,
            error: None,
        })
    }

    fn expr_query(&self, expr: &Expr) -> Result<Box<dyn Query>, SearchError> {
        let f = &self.fields;
        let all = || -> Box<dyn Query> { Box::new(AllQuery) };
        Ok(match expr {
            Expr::All => all(),
            Expr::Word(stems) => {
                let mut any: Vec<(Occur, Box<dyn Query>)> = Vec::new();
                for stem in stems {
                    for (field, boost) in [(f.title, TITLE_BOOST), (f.body, 1.0)] {
                        let term = TermQuery::new(
                            Term::from_field_text(field, &stem.to_lowercase()),
                            IndexRecordOption::WithFreqs,
                        );
                        any.push((
                            Occur::Should,
                            Box::new(BoostQuery::new(Box::new(term), boost)),
                        ));
                    }
                }
                Box::new(BooleanQuery::new(any))
            }
            Expr::Phrase(words) => match words.as_slice() {
                // A single quoted word is a substring of a word, without stems.
                [word] => Box::new(RegexQuery::from_pattern(
                    &format!(".*{}.*", regex_escape(&word.to_lowercase())),
                    f.raw,
                )?),
                _ => Box::new(PhraseQuery::new(
                    words
                        .iter()
                        .map(|w| Term::from_field_text(f.raw, &w.to_lowercase()))
                        .collect(),
                )),
            },
            Expr::Not(inner) => Box::new(BooleanQuery::new(vec![
                (Occur::Must, all()),
                (Occur::MustNot, self.expr_query(inner)?),
            ])),
            Expr::And(parts) | Expr::Or(parts) => {
                let occur = if matches!(expr, Expr::And(_)) {
                    Occur::Must
                } else {
                    Occur::Should
                };
                let mut clauses = Vec::with_capacity(parts.len());
                for part in parts {
                    clauses.push((occur, self.expr_query(part)?));
                }
                Box::new(BooleanQuery::new(clauses))
            }
        })
    }
}

/// The whole title, escaped, with found words in `<b>`: the result snippet
/// is cut at the outermost words, so the highlighting moves to the title.
fn mark_title(title: &str, snippet: &tantivy::snippet::Snippet) -> String {
    let fragment = snippet.fragment();
    let Some(start) = (!fragment.is_empty())
        .then(|| title.find(fragment))
        .flatten()
    else {
        return html_escape(title);
    };
    let mut out = String::with_capacity(title.len() + 16);
    let mut at = 0;
    for range in snippet.highlighted() {
        let (from, to) = (start + range.start, start + range.end);
        if from < at || title.get(from..to).is_none() {
            continue;
        }
        out.push_str(&html_escape(&title[at..from]));
        out.push_str("<b>");
        out.push_str(&html_escape(&title[from..to]));
        out.push_str("</b>");
        at = to;
    }
    out.push_str(&html_escape(&title[at..]));
    out
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(crate) fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
