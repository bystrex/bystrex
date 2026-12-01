#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Search restrictions (`arrFILTER`, `where`, `tags`, `from`/`to` of the search
//! page): scope, tags, change dates; title with highlighting.

use bystrex_search::{DocKind, IndexDoc, Scope, SearchFilter, SearchIndex, SearchRequest};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn doc(kind: DocKind, id: i64, iblock: &str, title: &str, tags: &[&str]) -> IndexDoc {
    IndexDoc {
        kind,
        id,
        iblock: iblock.into(),
        sections: Vec::new(),
        title: title.into(),
        text: format!("<p>{title}</p> текст"),
        url: Some(format!("/d{id}/")),
        sort: 500,
        date: 0,
        until: 0,
        changed: 1_700_000_000 + id * DAY,
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        props: serde_json::Map::new(),
    }
}

fn index() -> SearchIndex {
    let docs = [
        doc(DocKind::Page, 1, "", "О скидках", &["Акции"]),
        doc(
            DocKind::Element,
            2,
            "news",
            "Акция & скидки <2026>",
            &["акции", "город"],
        ),
        doc(DocKind::Element, 3, "news", "Новый офис", &["город"]),
        doc(DocKind::Element, 4, "articles", "Статья о скидках", &[]),
    ];
    let index = SearchIndex::in_memory(&[]).unwrap();
    assert_eq!(index.rebuild(docs.into_iter().map(Ok)).unwrap(), 4);
    index
}

fn ids(index: &SearchIndex, text: &str, filter: &SearchFilter) -> Vec<i64> {
    let r = index
        .search(&SearchRequest {
            text,
            offset: 0,
            limit: 50,
            now: NOW,
            by_date: true,
            filter,
        })
        .unwrap();
    r.hits.iter().map(|h| h.id).collect()
}

#[test]
fn scope_tags_and_dates() {
    let index = index();
    let all = SearchFilter::default();
    // Newest first: change date.
    assert_eq!(ids(&index, "скидки", &all), [4, 2, 1]);
    let news = SearchFilter {
        scope: Some(Scope {
            pages: false,
            iblocks: vec!["news".into()],
        }),
        ..SearchFilter::default()
    };
    assert_eq!(ids(&index, "скидки", &news), [2]);
    let pages = SearchFilter {
        scope: Some(Scope {
            pages: true,
            iblocks: Vec::new(),
        }),
        ..SearchFilter::default()
    };
    assert_eq!(ids(&index, "скидки", &pages), [1]);
    // An empty scope finds nothing.
    let nothing = SearchFilter {
        scope: Some(Scope::default()),
        ..SearchFilter::default()
    };
    assert!(ids(&index, "скидки", &nothing).is_empty());
    // Tags are case-insensitive; all at once; a tags-only search has no words.
    let tagged = |tags: &[&str]| SearchFilter {
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        ..SearchFilter::default()
    };
    assert_eq!(ids(&index, "скидки", &tagged(&["АКЦИИ"])), [2, 1]);
    assert_eq!(ids(&index, "", &tagged(&["город"])), [3, 2]);
    assert_eq!(ids(&index, "", &tagged(&["город", "акции"])), [2]);
    assert!(ids(&index, "", &tagged(&["нет такого"])).is_empty());
    assert!(ids(&index, "", &all).is_empty());
    // Change dates are inclusive.
    let dated = SearchFilter {
        changed_from: Some(1_700_000_000 + 2 * DAY),
        changed_to: Some(1_700_000_000 + 3 * DAY),
        ..SearchFilter::default()
    };
    assert_eq!(ids(&index, "", &dated), Vec::<i64>::new());
    assert_eq!(
        ids(
            &index,
            "",
            &SearchFilter {
                tags: vec!["город".into()],
                ..dated
            }
        ),
        [3, 2]
    );
}

#[test]
fn hits_carry_tags_date_and_marked_title() {
    let index = index();
    let filter = SearchFilter::default();
    let r = index
        .search(&SearchRequest {
            text: "скидки",
            offset: 0,
            limit: 50,
            now: NOW,
            by_date: true,
            filter: &filter,
        })
        .unwrap();
    let hit = r.hits.iter().find(|h| h.id == 2).unwrap();
    assert_eq!(hit.tags, ["акции", "город"]);
    assert_eq!(hit.changed, 1_700_000_000 + 2 * DAY);
    // The title is escaped and the found word is highlighted.
    assert_eq!(hit.title_html, "Акция &amp; <b>скидки</b> &lt;2026&gt;");
    let office = index
        .search(&SearchRequest {
            text: "текст",
            offset: 0,
            limit: 50,
            now: NOW,
            by_date: true,
            filter: &filter,
        })
        .unwrap();
    let hit = office.hits.iter().find(|h| h.id == 3).unwrap();
    assert_eq!(hit.title_html, "Новый офис");
}
