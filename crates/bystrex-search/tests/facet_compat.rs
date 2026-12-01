#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Facet counts are compatible with Bitrix: `facet_counts` cases
//! from `fixtures/compat/filter-cases.json` on the `facet-dataset` set.

use std::collections::BTreeMap;
use std::path::PathBuf;

use bystrex_core::filter::{FilterSpec, Selection};
use bystrex_core::schema::IblockSchema;
use bystrex_core::schema_file::SchemaFile;
use bystrex_search::doc::timestamp;
use bystrex_search::{DocKind, IndexDoc, ListQuery, SearchIndex};
use serde_json::{json, Value};

const SCHEMA: &str = r#"
[iblock]
code = "goods"
name = "Products"

[[property]]
code = "brand"
name = "Brand"
type = "string"
filterable = true

[[property]]
code = "color"
name = "Color"
type = "string"
multiple = true
filterable = true

[[property]]
code = "weight"
name = "Weight"
type = "number"
filterable = true

[[property]]
code = "price"
name = "Price"
type = "number"
filterable = true
"#;

fn cases() -> Vec<Value> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/filter-cases.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn schema() -> IblockSchema {
    let file = SchemaFile::parse(SCHEMA).unwrap();
    IblockSchema {
        header: file.iblock.unwrap(),
        properties: file.properties,
        landings: file.landings,
        file: "schema/goods.toml".into(),
    }
}

/// Section from the dataset → `id` of the section and its ancestors in the index.
fn sections(code: &str) -> (i64, Vec<i64>) {
    match code {
        "S1" => (1, vec![1]),
        "S1A" => (2, vec![2, 1]),
        _ => (3, vec![3]),
    }
}

fn date(v: &Value) -> i64 {
    v.as_str().map_or(0, timestamp)
}

fn docs(dataset: &Value) -> Vec<IndexDoc> {
    dataset["input"]["elements"]
        .as_array()
        .unwrap()
        .iter()
        // Inactive elements do not reach the index: the database does not export them.
        .filter(|e| e["active"] == true)
        .map(|e| {
            let mut props = serde_json::Map::new();
            for code in ["brand", "color", "weight", "price"] {
                if !e[code].is_null() {
                    props.insert(code.into(), e[code].clone());
                }
            }
            IndexDoc {
                kind: DocKind::Element,
                id: e["id"].as_i64().unwrap(),
                iblock: "goods".into(),
                sections: sections(e["section"].as_str().unwrap()).1,
                title: String::new(),
                text: String::new(),
                url: None,
                sort: 500,
                date: date(&e["active_from"]),
                until: date(&e["active_to"]),
                changed: 0,
                tags: Vec::new(),
                props,
            }
        })
        .collect()
}

/// Case selection → filter spec. A string value key is its lowercase text.
fn spec(selected: &Value) -> FilterSpec {
    let mut spec = FilterSpec::default();
    for (code, v) in selected.as_object().unwrap() {
        let selection = match v {
            Value::Array(values) => Selection::Values(
                values
                    .iter()
                    .map(|s| s.as_str().unwrap().to_lowercase())
                    .collect(),
            ),
            _ => Selection::Range {
                from: v["from"].as_f64(),
                to: v["to"].as_f64(),
            },
        };
        spec.items.insert(code.clone(), selection);
    }
    spec
}

#[test]
fn facet_counts_match_reference() {
    let all = cases();
    let dataset = all.iter().find(|c| c["id"] == "facet-dataset").unwrap();
    let now = timestamp(dataset["input"]["now"].as_str().unwrap());
    let schema = schema();
    let index = SearchIndex::in_memory(std::slice::from_ref(&schema)).unwrap();
    index.rebuild(docs(dataset).into_iter().map(Ok)).unwrap();

    let mut checked = 0;
    for case in all.iter().filter(|c| c["kind"] == "facet_counts") {
        let id = case["id"].as_str().unwrap();
        let input = &case["input"];
        let filter = spec(&input["selected"]);
        let r = index
            .list(&ListQuery {
                schema: &schema,
                section: Some(sections(input["section"].as_str().unwrap()).0),
                filter: &filter,
                offset: 0,
                limit: 100,
                now,
            })
            .unwrap();
        let want = &case["expected"];

        let mut ids = r.ids.clone();
        ids.sort();
        assert_eq!(json!(ids), want["matching_elements"], "{id}: selection");
        for facet in &r.facets {
            let expected = &want[&facet.code];
            if facet.kind == "values" {
                let got: BTreeMap<String, (u64, bool)> = facet
                    .values
                    .iter()
                    .map(|v| (v.label.clone(), (v.count, v.disabled)))
                    .collect();
                let exp: BTreeMap<String, (u64, bool)> = expected
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| {
                        (
                            v["value"].as_str().unwrap().to_owned(),
                            (v["count"].as_u64().unwrap(), v["disabled"] == true),
                        )
                    })
                    .collect();
                assert_eq!(got, exp, "{id}: {}", facet.code);
            } else {
                let got = json!({
                    "min": facet.min, "max": facet.max,
                    "filtered_min": facet.filtered_min, "filtered_max": facet.filtered_max,
                });
                let norm = |v: &Value| -> Value {
                    let f = |k: &str| v[k].as_f64().map_or(Value::Null, |x| json!(x));
                    json!({
                        "min": f("min"), "max": f("max"),
                        "filtered_min": f("filtered_min"), "filtered_max": f("filtered_max"),
                    })
                };
                assert_eq!(norm(&got), norm(expected), "{id}: {}", facet.code);
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 8);
}
