//! Compatibility cases: `fixtures/compat/filter-cases.json`
//! (`value_to_segment`, `parse_url` and `build_url` cases for lists, strings and numbers).
//! Prices come with the "Catalog" module; links to elements and sections are separate.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use super::*;
use crate::schema::IblockHeader;

fn cases() -> Vec<Value> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/filter-cases.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn decode(text: &str) -> String {
    percent_encoding::percent_decode_str(text)
        .decode_utf8_lossy()
        .into_owned()
}

fn kind(name: &str) -> Option<PropertyType> {
    match name {
        "список" | "list" => Some(PropertyType::Enum),
        "строка" | "string" => Some(PropertyType::String),
        "число" => Some(PropertyType::Number),
        _ => None,
    }
}

fn property(kind: PropertyType, code: &str) -> PropertySchema {
    PropertySchema {
        code: code.to_owned(),
        name: code.to_owned(),
        kind,
        multiple: false,
        required: false,
        filterable: true,
        sortable: false,
        reference: None,
        values: Vec::new(),
        value_xml_ids: BTreeMap::new(),
        value_ids: Default::default(),
        legacy_id: None,
    }
}

/// The property set from the `dataset` case; properties without a code get the code `P<id>`.
fn dataset(case: &Value) -> (IblockSchema, BTreeMap<String, Vec<(String, String)>>) {
    let mut properties = Vec::new();
    let mut known = BTreeMap::new();
    for p in case["input"]["properties"].as_array().unwrap() {
        let Some(kind) = kind(p["type"].as_str().unwrap()) else {
            continue;
        };
        let id = p["id"].as_i64().unwrap();
        let code = match p["code"].as_str().unwrap() {
            "" => format!("P{id}"),
            code => code.to_owned(),
        };
        let mut prop = property(kind, &code);
        prop.legacy_id = Some(id);
        let mut values = Vec::new();
        for v in p["values"].as_array().into_iter().flatten() {
            let label = v["name"].as_str().or(v.as_str()).unwrap().to_owned();
            if kind == PropertyType::Enum {
                prop.values.push(label.clone());
                prop.value_xml_ids
                    .insert(label.clone(), v["xml_id"].as_str().unwrap().to_owned());
            }
            values.push((value_key(&label), label));
        }
        known.insert(code, values);
        properties.push(prop);
    }
    let header: IblockHeader =
        serde_json::from_value(serde_json::json!({ "code": "t", "name": "t" })).unwrap();
    let schema = IblockSchema {
        header,
        properties,
        landings: Vec::new(),
        file: String::new(),
    };
    (schema, known)
}

#[test]
fn value_segments_match_reference() {
    let mut checked = 0;
    for case in cases().iter().filter(|c| c["kind"] == "value_to_segment") {
        let input = &case["input"];
        let Some(kind) = input["property_kind"].as_str().and_then(kind) else {
            continue;
        };
        let mut prop = property(kind, "X");
        let label = input["name"].as_str().or(input["value"].as_str());
        let Some(label) = label.or(input["values"][0].as_str()) else {
            continue;
        };
        if kind == PropertyType::Enum {
            prop.values.push(label.to_owned());
            let xml_id = input["xml_id"].as_str().unwrap_or_default();
            prop.value_xml_ids
                .insert(label.to_owned(), xml_id.to_owned());
        }
        let want = case["expected"]["segment"].as_str().map(decode);
        assert_eq!(legacy_segment(&prop, label), want, "{}", case["id"]);
        checked += 1;
    }
    assert!(checked >= 8, "cases checked: {checked}");
}

#[test]
fn parsed_urls_match_reference() {
    let all = cases();
    let datasets: BTreeMap<&str, &Value> = all
        .iter()
        .filter(|c| c["kind"] == "dataset")
        .map(|c| (c["id"].as_str().unwrap(), c))
        .collect();
    let mut checked = 0;
    for case in all.iter().filter(|c| c["kind"] == "parse_url") {
        let Some(data) = case["input"]["dataset"]
            .as_str()
            .and_then(|d| datasets.get(d))
        else {
            continue;
        };
        let (schema, known) = dataset(data);
        let path = case["input"]["smart_filter_path_decoded"].as_str().unwrap();
        let spec = LegacyFilter::parse(path, &schema)
            .resolve(&schema, |code| known.get(code).cloned().unwrap_or_default());

        let mut want: BTreeMap<String, Selection> = BTreeMap::new();
        for c in case["expected"]["conditions"].as_array().unwrap() {
            let name = c["property"].as_str().unwrap();
            let code = match name.strip_prefix("(id").and_then(|r| r.split_once(',')) {
                Some((id, _)) => format!("P{id}"),
                None => name.to_uppercase(),
            };
            let Some(prop) = schema
                .properties
                .iter()
                .find(|p| p.code.eq_ignore_ascii_case(&code))
            else {
                continue; // prices and element links are not checked here
            };
            let selection = if let Some(values) = c["values"].as_array() {
                let mut keys: Vec<String> = values
                    .iter()
                    .map(|v| value_key(v.as_str().unwrap()))
                    .collect();
                keys.sort();
                keys.dedup();
                Selection::Values(keys)
            } else {
                let bound = |k: &str| c[k].as_str().and_then(parse_num);
                Selection::Range {
                    from: bound("from"),
                    to: bound("to"),
                }
            };
            if !matches!(
                selection,
                Selection::Range {
                    from: None,
                    to: None
                }
            ) {
                want.insert(prop.code.clone(), selection);
            }
        }
        assert_eq!(spec.items, want, "{}: {path}", case["id"]);
        checked += 1;
    }
    assert!(checked >= 20, "cases checked: {checked}");
}

fn with_values(mut prop: PropertySchema, values: &[(&str, &str)]) -> PropertySchema {
    for (label, xml_id) in values {
        prop.values.push((*label).to_owned());
        prop.value_xml_ids
            .insert((*label).to_owned(), (*xml_id).to_owned());
    }
    prop
}

#[test]
fn built_urls_match_reference() {
    let all = cases();
    let case = |id: &str| all.iter().find(|c| c["id"] == id).unwrap().clone();
    let expected = |id: &str| decode(case(id)["expected"]["url"].as_str().unwrap());

    // The `url-build-full` set without prices and the section link.
    let mut no_code = property(PropertyType::String, "P4");
    no_code.legacy_id = Some(4);
    let color = [
        ("Red", "red"),
        ("Тёмно-синий", "dark blue/navy"),
        ("Без кода", ""),
    ];
    let brand = [
        ("Nike Air", "nike"),
        ("Adidas Originals", "adidas originals"),
    ];
    let header: IblockHeader = serde_json::from_value(serde_json::json!({
        "code": "t", "name": "t", "filter_urls": "bitrix"
    }))
    .unwrap();
    let schema = IblockSchema {
        header,
        properties: vec![
            with_values(property(PropertyType::Enum, "COLOR_REF"), &color),
            no_code,
            with_values(property(PropertyType::Enum, "BRAND_REF"), &brand),
            property(PropertyType::Number, "WEIGHT"),
        ],
        landings: Vec::new(),
        file: String::new(),
    };
    let known = |code: &str| -> Vec<(String, String)> {
        let labels: Vec<&str> = match code {
            "COLOR_REF" => color.iter().map(|(l, _)| *l).collect(),
            "BRAND_REF" => brand.iter().map(|(l, _)| *l).collect(),
            "P4" => vec!["Красный/Белый", "Samsung"],
            _ => Vec::new(),
        };
        labels
            .iter()
            .map(|l| (value_key(l), (*l).to_owned()))
            .collect()
    };
    let mut spec = FilterSpec::default();
    for (code, labels) in [
        ("COLOR_REF", vec!["Тёмно-синий", "Red", "Без кода"]),
        ("P4", vec!["Красный/Белый", "Samsung"]),
        ("BRAND_REF", vec!["Adidas Originals", "Nike Air"]),
    ] {
        let keys = labels.iter().map(|l| value_key(l)).collect();
        spec.insert(code, Selection::Values(keys)).unwrap();
    }
    let weight = Selection::Range {
        from: Some(1.5),
        to: Some(20.0),
    };
    spec.insert("WEIGHT", weight).unwrap();

    let base = "/catalog/phones/";
    let want: Vec<String> = expected("url-build-full")
        .split('/')
        .filter(|s| !s.starts_with("price-") && !s.starts_with("cat-"))
        .map(str::to_owned)
        .collect();
    assert_eq!(spec.url(base, &schema, known), want.join("/"));
    let clear = format!(
        "{base}filter/{}/apply/",
        legacy_segments(&FilterSpec::default(), &schema, known)
    );
    assert_eq!(clear, expected("url-build-clear"));
}
