#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Search is compatible with Bitrix; cases are in `fixtures/compat/search-cases.json`.

use bystrex_search::query::parse;
use bystrex_search::{guess_layout, is_stop, stem, text_stems};
use serde_json::Value;

fn cases() -> Vec<Value> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/compat/search-cases.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn case(kind: &str) -> Value {
    cases().into_iter().find(|c| c["kind"] == kind).unwrap()
}

fn upper(word: &str) -> String {
    word.to_uppercase().replace('Ё', "Е")
}

#[test]
fn stems_match_table() {
    let table = case("stem_table");
    let pairs = table["pairs"].as_array().unwrap();
    let mut wrong = Vec::new();
    for pair in pairs {
        let word = upper(pair["word"].as_str().unwrap());
        let got = stem(&word);
        let want = pair["stem"].as_str().unwrap();
        let stop = pair["is_stop"].as_bool().unwrap_or(false);
        if got != want || is_stop(&got) != stop {
            wrong.push(format!("{word}: {got} (expected {want}, stop {stop})"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        pairs.len(),
        wrong.join("\n")
    );
}

#[test]
fn texts_become_stems() {
    for item in case("text_to_stems")["items"].as_array().unwrap() {
        let text = item["text"].as_str().unwrap();
        let want: Vec<(String, u32)> = match &item["stems"] {
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| (k.clone(), u32::try_from(v.as_u64().unwrap()).unwrap()))
                .collect(),
            _ => Vec::new(),
        };
        let mut got = text_stems(text);
        let mut want_sorted = want.clone();
        got.sort();
        want_sorted.sort();
        assert_eq!(got, want_sorted, "{text}");
    }
}

#[test]
fn queries_parse_like_bitrix() {
    for item in case("query_normalize")["items"].as_array().unwrap() {
        let query = item["query"].as_str().unwrap();
        let code = item["error_code"].as_u64().unwrap();
        let (result, text) = parse(query);
        let got = result.as_ref().err().map_or(0, |e| u64::from(e.code()));
        assert_eq!(got, code, "{query}: {result:?}");
        // For an empty query Bitrix shows the expression differently; check the rest.
        if code != 3 {
            // The reference shows quoted phrases in Russian: `<фраза N>`.
            let want = item["normalized"]
                .as_str()
                .unwrap()
                .replace("<фраза", "<phrase");
            assert_eq!(text, want, "{query}");
        }
    }
}

#[test]
fn wrong_layout_is_converted() {
    for item in case("keyboard_layout")["items"].as_array().unwrap() {
        let query = item["query"].as_str().unwrap();
        let want = item["converted"].as_str();
        assert_eq!(guess_layout(query).as_deref(), want, "{query}");
    }
}
