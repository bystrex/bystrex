#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Search suggestions: titles, prefix of the last word, order and highlighting.

use bystrex_search::{DocKind, IndexDoc, Scope, SearchFilter, SearchIndex, SuggestRequest};

const NOW: i64 = 1_800_000_000;

fn page(id: i64, title: &str) -> IndexDoc {
    IndexDoc {
        kind: DocKind::Page,
        id,
        iblock: String::new(),
        sections: Vec::new(),
        title: title.into(),
        text: "Телефон в тексте не участвует.".into(),
        url: Some(format!("/p{id}/")),
        sort: 500,
        date: 1_700_000_000 + id * 86_400,
        until: 0,
        changed: 0,
        tags: Vec::new(),
        props: serde_json::Map::new(),
    }
}

fn index() -> SearchIndex {
    let mut old = page(6, "Телефон старый");
    old.until = NOW - 1;
    let mut hidden = page(7, "Телефон без адреса");
    hidden.url = None;
    let docs = [
        page(1, "Телефон Samsung Galaxy"),
        page(2, "Чехол для телефона Samsung"),
        page(3, "Samsung телефон"),
        page(4, "Телевизор Samsung"),
        page(5, "Ёлка <новогодняя>"),
        page(8, "Ноутбук"),
        old,
        hidden,
    ];
    let index = SearchIndex::in_memory(&[]).unwrap();
    index.rebuild(docs.into_iter().map(Ok)).unwrap();
    index
}

fn suggest(
    index: &SearchIndex,
    text: &str,
    min_prefix: usize,
    by_date: bool,
) -> Vec<(i64, String)> {
    index
        .suggest(&SuggestRequest {
            text,
            min_prefix,
            limit: 5,
            now: NOW,
            by_date,
            filter: &SearchFilter::default(),
        })
        .unwrap()
        .into_iter()
        .map(|s| (s.id, s.title_html))
        .collect()
}

fn ids(index: &SearchIndex, text: &str, min_prefix: usize) -> Vec<i64> {
    suggest(index, text, min_prefix, false)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

#[test]
fn matches_titles_by_word_start() {
    let index = index();
    // The last word is a prefix; an earlier match ranks higher, then alphabetical.
    assert_eq!(ids(&index, "тел", 2), [4, 1, 3, 2]);
    // A trailing space means a whole word; document text does not take part.
    assert_eq!(ids(&index, "телефон ", 2), [1, 3]);
    // Shorter than `l` is also a whole word.
    assert!(ids(&index, "тел", 5).is_empty());
    // The query in a row ranks highest.
    assert_eq!(ids(&index, "samsung тел", 2), [3, 4, 1, 2]);
    assert!(ids(&index, "nokia тел", 2).is_empty());
    assert!(ids(&index, "", 2).is_empty());
}

#[test]
fn highlights_and_orders_by_date() {
    let index = index();
    let found = suggest(&index, "samsung тел", 2, false);
    assert_eq!(found[2], (1, "<b>Тел</b>ефон <b>Samsung</b> Galaxy".into()));
    // "ё" matches "е"; the rest of the title is escaped.
    assert_eq!(
        suggest(&index, "елк", 2, false),
        [(5, "<b>Ёлк</b>а &lt;новогодняя&gt;".into())]
    );
    let by_date: Vec<i64> = suggest(&index, "samsung", 2, true)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(by_date, [4, 3, 2, 1]);
}

#[test]
fn scope_limits_suggestions() {
    let index = SearchIndex::in_memory(&[]).unwrap();
    let mut element = page(9, "Телефон из каталога");
    element.kind = DocKind::Element;
    element.iblock = "goods".into();
    let docs = [page(1, "Телефон на странице"), element];
    index.rebuild(docs.into_iter().map(Ok)).unwrap();
    let only = |scope: Scope| {
        let filter = SearchFilter {
            scope: Some(scope),
            ..SearchFilter::default()
        };
        index
            .suggest(&SuggestRequest {
                text: "тел",
                min_prefix: 2,
                limit: 5,
                now: NOW,
                by_date: false,
                filter: &filter,
            })
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        only(Scope {
            pages: true,
            iblocks: Vec::new()
        }),
        [1]
    );
    assert_eq!(
        only(Scope {
            pages: false,
            iblocks: vec!["goods".into()]
        }),
        [9]
    );
    assert_eq!(only(Scope::default()), Vec::<i64>::new());
}
