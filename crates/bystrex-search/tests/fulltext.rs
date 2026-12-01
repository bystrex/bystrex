#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Site search: word stems, operators, phrases, query errors, sorting.

use bystrex_search::{DocKind, IndexDoc, SearchFilter, SearchIndex, SearchRequest};

const NOW: i64 = 1_800_000_000;

fn page(id: i64, title: &str, text: &str) -> IndexDoc {
    IndexDoc {
        kind: DocKind::Page,
        id,
        iblock: String::new(),
        sections: Vec::new(),
        title: title.into(),
        text: format!("<p>{text}</p>"),
        url: Some(format!("/p{id}/")),
        sort: 500,
        date: 1_700_000_000 + id * 86_400,
        until: 0,
        changed: 1_700_000_000 + id * 86_400,
        tags: Vec::new(),
        props: serde_json::Map::new(),
    }
}

fn index() -> SearchIndex {
    let docs = [
        page(
            1,
            "Красный телефон Samsung",
            "Смартфон Samsung Galaxy, красный корпус.",
        ),
        page(2, "Синий телефон", "Синие телефоны Nokia."),
        page(3, "Ноутбук Lenovo", "Ноутбук для работы, 15.6 дюймов."),
        page(4, "Телефон Иванова", "Контакты: Иванов Пётр."),
    ];
    let index = SearchIndex::in_memory(&[]).unwrap();
    assert_eq!(index.rebuild(docs.into_iter().map(Ok)).unwrap(), 4);
    index
}

fn find(index: &SearchIndex, text: &str, by_date: bool) -> (Vec<i64>, Option<u8>) {
    let r = index
        .search(&SearchRequest {
            text,
            offset: 0,
            limit: 50,
            now: NOW,
            by_date,
            filter: &SearchFilter::default(),
        })
        .unwrap();
    let mut ids: Vec<i64> = r.hits.iter().map(|h| h.id).collect();
    if !by_date {
        ids.sort();
    }
    (ids, r.error.map(|e| e.code()))
}

#[test]
fn words_operators_and_phrases() {
    let index = index();
    let ids = |q: &str| find(&index, q, false).0;
    assert_eq!(ids("красные телефоны"), [1]);
    assert_eq!(ids("красный или синий"), [1, 2]);
    assert_eq!(ids("телефон не синий"), [1, 4]);
    assert_eq!(ids("телефон ~samsung"), [2, 4]);
    assert_eq!(ids("(красный | синий) телефон"), [1, 2]);
    // A phrase is whole words in a row; a single quoted word is a substring.
    assert_eq!(ids("\"samsung galaxy\""), [1]);
    assert!(ids("\"galaxy samsung\"").is_empty());
    assert_eq!(ids("\"alax\""), [1]);
    // Surnames in -ов, "ё", numbers and hyphenated word parts.
    assert_eq!(ids("иванов"), [4]);
    assert_eq!(ids("петр"), [4]);
    assert_eq!(ids("дюйм"), [3]);
    assert_eq!(ids("15"), [3]);
}

#[test]
fn errors_and_order() {
    let index = index();
    assert_eq!(find(&index, "(телефон", false), (vec![], Some(1)));
    assert_eq!(find(&index, "и", false), (vec![], Some(3)));
    assert_eq!(find(&index, "телефон", true).0, [4, 2, 1]);
    let r = index
        .search(&SearchRequest {
            text: "синие",
            offset: 0,
            limit: 50,
            now: NOW,
            by_date: false,
            filter: &SearchFilter::default(),
        })
        .unwrap();
    // Every form of a word with the same stem is highlighted.
    assert!(
        r.hits[0].snippet.contains("<b>Синие</b>"),
        "{}",
        r.hits[0].snippet
    );
}
