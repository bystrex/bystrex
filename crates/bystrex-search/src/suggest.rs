//! Search suggestions: a fast title search while the visitor types a query.
//!
//! Only titles are searched, as whole words and without stems; every query word
//! must be in the title, the last one as a word prefix. Order: titles with the
//! query in a row first, then more matched words, an earlier first match,
//! alphabetical; when sorted by date, newest first.

use std::cmp::Reverse;

use serde::Serialize;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, RegexQuery, TermQuery};
use tantivy::schema::{IndexRecordOption, Value};
use tantivy::{TantivyDocument, Term};

use crate::doc::DocKind;
use crate::error::SearchError;
use crate::fulltext::regex_escape;
use crate::index::SearchIndex;
use crate::scope::SearchFilter;
use crate::words::{canonical, split};

/// How many found documents are sorted for suggestions.
const CANDIDATES: usize = 1000;

/// A suggestion query.
#[derive(Debug, Clone, Copy)]
pub struct SuggestRequest<'a> {
    pub text: &'a str,
    /// A last word of this length or longer is searched as a word prefix
    /// (the `l` parameter in Bitrix) unless the query ends with a space.
    pub min_prefix: usize,
    pub limit: usize,
    /// Search time (Unix seconds): elements outside their activity dates are not found.
    pub now: i64,
    pub by_date: bool,
    /// Where to search (suggestion categories); everywhere by default.
    pub filter: &'a SearchFilter,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suggestion {
    pub kind: DocKind,
    /// Infoblock code; empty for pages.
    pub iblock: String,
    pub id: i64,
    pub title: String,
    /// Title with matched words in `<b>`; the HTML is safe.
    pub title_html: String,
    /// Matched parts of the title: byte ranges of `title`, in order.
    #[serde(skip)]
    pub marks: Vec<(usize, usize)>,
    pub url: String,
}

/// Query words and the matching rule for the last one.
struct Words {
    words: Vec<String>,
    prefix: bool,
}

impl Words {
    fn parse(text: &str, min_prefix: usize) -> Self {
        let words: Vec<String> = split(text)
            .map(|(_, _, w)| canonical(w).to_lowercase())
            .collect();
        let prefix = !text.ends_with(char::is_whitespace)
            && words
                .last()
                .is_some_and(|w| w.chars().count() >= min_prefix.max(1));
        Self { words, prefix }
    }

    /// Match of a title word against query word `j`: how many characters matched.
    fn hit(&self, j: usize, word: &str) -> Option<usize> {
        let want = self.words.get(j)?;
        if self.prefix && j + 1 == self.words.len() {
            word.starts_with(want.as_str())
                .then(|| want.chars().count())
        } else {
            (word == want).then(|| word.chars().count())
        }
    }

    fn hit_any(&self, word: &str) -> Option<usize> {
        (0..self.words.len()).find_map(|j| self.hit(j, word))
    }
}

/// The title's place in the suggestions and match highlighting.
struct Ranked {
    key: (Reverse<i64>, Reverse<bool>, Reverse<usize>, usize, String),
    suggestion: Suggestion,
}

fn rank(words: &Words, mut s: Suggestion, date: i64) -> Ranked {
    let title_words: Vec<(usize, usize, String)> = split(&s.title)
        .map(|(from, to, w)| (from, to, canonical(w).to_lowercase()))
        .collect();
    let n = words.words.len();
    let phrase = title_words.windows(n).any(|window| {
        window
            .iter()
            .enumerate()
            .all(|(j, (_, _, w))| words.hit(j, w).is_some())
    });
    let mut matched = 0;
    let mut first = usize::MAX;
    let mut html = String::with_capacity(s.title.len() + 16);
    let mut at = 0;
    let mut marks = Vec::new();
    for (position, (from, to, word)) in title_words.iter().enumerate() {
        let Some(chars) = words.hit_any(word) else {
            continue;
        };
        matched += 1;
        first = first.min(position);
        let end = s.title[*from..*to]
            .char_indices()
            .nth(chars)
            .map_or(*to, |(i, _)| from + i);
        escape_into(&mut html, &s.title[at..*from]);
        html.push_str("<b>");
        escape_into(&mut html, &s.title[*from..end]);
        html.push_str("</b>");
        marks.push((*from, end));
        at = end;
    }
    escape_into(&mut html, &s.title[at..]);
    s.title_html = html;
    s.marks = marks;
    Ranked {
        key: (
            Reverse(date),
            Reverse(phrase),
            Reverse(matched),
            first,
            s.title.to_lowercase(),
        ),
        suggestion: s,
    }
}

fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

impl SearchIndex {
    /// Title suggestions: up to `limit` documents with a URL.
    pub fn suggest(&self, req: &SuggestRequest<'_>) -> Result<Vec<Suggestion>, SearchError> {
        let words = Words::parse(req.text, req.min_prefix);
        if words.words.is_empty() || req.limit == 0 {
            return Ok(Vec::new());
        }
        let f = &self.fields;
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for (j, word) in words.words.iter().enumerate() {
            let query: Box<dyn Query> = if words.prefix && j + 1 == words.words.len() {
                Box::new(RegexQuery::from_pattern(
                    &format!("{}.*", regex_escape(word)),
                    f.title_raw,
                )?)
            } else {
                Box::new(TermQuery::new(
                    Term::from_field_text(f.title_raw, word),
                    IndexRecordOption::Basic,
                ))
            };
            clauses.push((Occur::Must, query));
        }
        clauses.push((
            Occur::Must,
            Box::new(TermQuery::new(
                Term::from_field_text(f.linked, "1"),
                IndexRecordOption::Basic,
            )),
        ));
        clauses.push((Occur::Must, self.active_at(req.now)));
        clauses.extend(req.filter.clauses(f));
        let query = BooleanQuery::new(clauses);

        let searcher = self.reader.searcher();
        let top = searcher.search(&query, &TopDocs::with_limit(CANDIDATES).order_by_score())?;
        let mut ranked = Vec::with_capacity(top.len());
        for (_, address) in top {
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
            let date = if req.by_date {
                searcher
                    .segment_reader(address.segment_ord)
                    .fast_fields()
                    .i64("date")?
                    .first(address.doc_id)
                    .unwrap_or(0)
            } else {
                0
            };
            let suggestion = Suggestion {
                kind,
                iblock: text(f.iblock),
                id: doc.get_first(f.id).and_then(|v| v.as_i64()).unwrap_or(0),
                title: text(f.title),
                title_html: String::new(),
                marks: Vec::new(),
                url: text(f.url),
            };
            ranked.push(rank(&words, suggestion, date));
        }
        ranked.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(ranked
            .into_iter()
            .take(req.limit)
            .map(|r| r.suggestion)
            .collect())
    }
}
