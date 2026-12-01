#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Facet counts and selection on the vacancies dataset (the same one as `fixtures/filter.json`).

use std::collections::BTreeMap;

use bystrex_core::filter::{FilterSpec, Selection};
use bystrex_core::schema::IblockSchema;
use bystrex_core::schema_file::SchemaFile;
use bystrex_search::{
    DocKind, IndexDoc, ListQuery, ListResult, SearchFilter, SearchIndex, SearchRequest,
};
use serde_json::json;

const SCHEMA: &str = r#"
[iblock]
code = "vacancies"
name = "Вакансии"

[[property]]
code = "CITY"
name = "Город"
type = "string"
filterable = true

[[property]]
code = "EMPLOYMENT"
name = "Занятость"
type = "enum"
values = ["Полная", "Частичная", "Удалённая"]
filterable = true

[[property]]
code = "SALARY"
name = "Зарплата"
type = "number"
filterable = true

[[property]]
code = "SKILLS"
name = "Навыки"
type = "string"
multiple = true
filterable = true
"#;

const IT: i64 = 1;
const NOW: i64 = 1_800_000_000;
const SALES: i64 = 2;

fn schema() -> IblockSchema {
    let file = SchemaFile::parse(SCHEMA).unwrap();
    IblockSchema {
        header: file.iblock.unwrap(),
        properties: file.properties,
        landings: file.landings,
        file: "schema/vacancies.toml".into(),
    }
}

fn docs() -> Vec<IndexDoc> {
    let rows = [
        (
            1,
            IT,
            "Rust-разработчик",
            "Москва",
            "Полная",
            250000,
            vec!["Rust", "SQL"],
        ),
        (
            2,
            IT,
            "Фронтенд-разработчик",
            "Санкт-Петербург",
            "Полная",
            180000,
            vec!["JavaScript", "CSS"],
        ),
        (
            3,
            IT,
            "Тестировщик",
            "Москва",
            "Частичная",
            90000,
            vec!["SQL"],
        ),
        (
            4,
            IT,
            "DevOps-инженер",
            "Казань",
            "Удалённая",
            220000,
            vec!["Linux", "SQL"],
        ),
        (
            5,
            IT,
            "Аналитик данных",
            "Москва",
            "Удалённая",
            160000,
            vec!["SQL", "Python"],
        ),
        (
            6,
            SALES,
            "Менеджер по продажам",
            "Москва",
            "Полная",
            80000,
            vec!["CRM"],
        ),
        (
            7,
            SALES,
            "Аккаунт-менеджер",
            "Санкт-Петербург",
            "Полная",
            95000,
            vec!["CRM", "Английский"],
        ),
        (
            8,
            SALES,
            "Оператор колл-центра",
            "Казань",
            "Частичная",
            45000,
            vec![],
        ),
        (
            9,
            SALES,
            "Руководитель отдела продаж",
            "Москва",
            "Полная",
            200000,
            vec!["CRM"],
        ),
    ];
    rows.into_iter()
        .map(
            |(id, section, title, city, employment, salary, skills)| IndexDoc {
                kind: DocKind::Element,
                id,
                iblock: "vacancies".into(),
                sections: vec![section],
                title: title.into(),
                text: format!("<p>Вакансия: {title}. Город {city}.</p>"),
                url: Some(format!("/vacancies/{id}/")),
                sort: 500,
                date: 1_700_000_000 + id * 86_400,
                until: 0,
                changed: 0,
                tags: Vec::new(),
                props: json!({
                    "CITY": city, "EMPLOYMENT": employment, "SALARY": salary, "SKILLS": skills
                })
                .as_object()
                .unwrap()
                .clone(),
            },
        )
        .collect()
}

fn index(schema: &IblockSchema) -> SearchIndex {
    let index = SearchIndex::in_memory(std::slice::from_ref(schema)).unwrap();
    assert_eq!(index.rebuild(docs().into_iter().map(Ok)).unwrap(), 9);
    index
}

fn list(
    index: &SearchIndex,
    schema: &IblockSchema,
    section: Option<i64>,
    spec: &FilterSpec,
) -> ListResult {
    index
        .list(&ListQuery {
            schema,
            section,
            filter: spec,
            offset: 0,
            limit: 20,
            now: NOW,
        })
        .unwrap()
}

/// Property counts: key → number.
fn counts(result: &ListResult, code: &str) -> BTreeMap<String, u64> {
    let facet = result.facets.iter().find(|f| f.code == code).unwrap();
    facet
        .values
        .iter()
        .map(|v| (v.key.clone(), v.count))
        .collect()
}

fn expect(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
    pairs.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect()
}

fn sorted(mut ids: Vec<i64>) -> Vec<i64> {
    ids.sort();
    ids
}

#[test]
fn whole_list_counts_every_value() {
    let schema = schema();
    let index = index(&schema);
    let r = list(&index, &schema, None, &FilterSpec::default());
    assert_eq!(r.total, 9);
    // Newest first when sort is equal.
    assert_eq!(r.ids, vec![9, 8, 7, 6, 5, 4, 3, 2, 1]);
    assert_eq!(
        counts(&r, "CITY"),
        expect(&[("moskva", 5), ("sankt-peterburg", 2), ("kazan", 2)])
    );
    let employment: Vec<_> = r.facets[1]
        .values
        .iter()
        .map(|v| (v.label.as_str(), v.count))
        .collect();
    assert_eq!(
        employment,
        vec![("Полная", 5), ("Частичная", 2), ("Удалённая", 2)]
    );
    assert_eq!(r.facets[2].kind, "range");
    assert_eq!(
        (r.facets[2].min, r.facets[2].max),
        (Some(45000.0), Some(250000.0))
    );
    assert_eq!(counts(&r, "SKILLS")["sql"], 4);
    assert_eq!(counts(&r, "SKILLS")["crm"], 3);
}

#[test]
fn own_property_is_counted_without_its_selection() {
    let schema = schema();
    let index = index(&schema);
    let mut spec = FilterSpec::default();
    spec.insert(
        "CITY",
        Selection::Values(vec!["moskva".into(), "kazan".into()]),
    )
    .unwrap();
    spec.insert("EMPLOYMENT", Selection::Values(vec!["polnaya".into()]))
        .unwrap();
    let r = list(&index, &schema, None, &spec);
    assert_eq!(sorted(r.ids.clone()), vec![1, 6, 9]);
    assert_eq!(
        counts(&r, "CITY"),
        expect(&[("moskva", 3), ("sankt-peterburg", 2), ("kazan", 0)])
    );
    assert_eq!(
        counts(&r, "EMPLOYMENT"),
        expect(&[("polnaya", 3), ("chastichnaya", 2), ("udalyennaya", 2)])
    );
    assert_eq!(counts(&r, "SKILLS")["crm"], 2);
    assert_eq!(counts(&r, "SKILLS")["python"], 0);
    assert!(
        r.facets[0]
            .values
            .iter()
            .find(|v| v.key == "kazan")
            .unwrap()
            .selected
    );
}

#[test]
fn section_limits_universe() {
    let schema = schema();
    let index = index(&schema);
    let mut spec = FilterSpec::default();
    spec.insert("CITY", Selection::Values(vec!["moskva".into()]))
        .unwrap();
    let r = list(&index, &schema, Some(IT), &spec);
    assert_eq!(sorted(r.ids.clone()), vec![1, 3, 5]);
    assert_eq!(
        counts(&r, "CITY"),
        expect(&[("moskva", 3), ("sankt-peterburg", 1), ("kazan", 1)])
    );
    let skills = counts(&r, "SKILLS");
    assert_eq!(
        (skills["rust"], skills["sql"], skills["javascript"]),
        (1, 3, 0)
    );
    assert!(
        !skills.contains_key("crm"),
        "sales skills not from this section"
    );
}

#[test]
fn range_and_unknown_value() {
    let schema = schema();
    let index = index(&schema);
    let mut spec = FilterSpec::default();
    spec.insert(
        "SALARY",
        Selection::Range {
            from: Some(90000.0),
            to: Some(200000.0),
        },
    )
    .unwrap();
    let r = list(&index, &schema, None, &spec);
    assert_eq!(sorted(r.ids.clone()), vec![2, 3, 5, 7, 9]);
    assert_eq!(
        counts(&r, "CITY"),
        expect(&[("moskva", 3), ("sankt-peterburg", 2), ("kazan", 0)])
    );
    assert_eq!(
        (r.facets[2].from, r.facets[2].to),
        (Some(90000.0), Some(200000.0))
    );

    let mut spec = FilterSpec::default();
    spec.insert("CITY", Selection::Values(vec!["omsk".into()]))
        .unwrap();
    let r = list(&index, &schema, None, &spec);
    assert_eq!(r.total, 0);
}

#[test]
fn paging_and_fulltext() {
    let schema = schema();
    let index = index(&schema);
    let r = index
        .list(&ListQuery {
            schema: &schema,
            section: None,
            filter: &FilterSpec::default(),
            offset: 3,
            limit: 2,
            now: NOW,
        })
        .unwrap();
    assert_eq!((r.ids, r.total), (vec![6, 5], 9));

    // "вакансии" finds "Вакансия" by stem; ё and е are the same.
    let found = index.search(&req("вакансии разработчик")).unwrap();
    let mut ids: Vec<i64> = found.hits.iter().map(|h| h.id).collect();
    ids.sort();
    assert_eq!(ids, vec![1, 2]);
    assert!(found.hits[0].snippet.contains("<b>"), "{:?}", found.hits);
    assert_eq!(index.search(&req("удаленная")).unwrap().total, 0);
}

fn req(text: &str) -> SearchRequest<'_> {
    SearchRequest {
        text,
        offset: 0,
        limit: 10,
        now: NOW,
        by_date: false,
        filter: &FILTER,
    }
}

static FILTER: SearchFilter = SearchFilter {
    scope: None,
    tags: Vec::new(),
    changed_from: None,
    changed_to: None,
};
