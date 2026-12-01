use std::path::PathBuf;

use serde_json::Value;

use super::*;

/// `translit` cases from `fixtures/compat/seo-cases.json`.
#[test]
fn matches_reference_cases() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/seo-cases.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut checked = 0;
    // The table depends on the interface language; Bystrex repeats the Russian one.
    let russian = |c: &&Value| {
        c["kind"] == "translit" && c["input"]["lang"].as_str().is_none_or(|l| l == "ru")
    };
    for case in cases.iter().filter(russian) {
        let p = &case["input"]["params"];
        let mut opts = if p.as_object().is_some_and(|o| o.is_empty()) {
            Translit::EXCHANGE
        } else {
            Translit::CODE
        };
        if let Some(n) = p["max_len"].as_u64() {
            opts.max_len = usize::try_from(n).unwrap();
        }
        opts.case = match &p["change_case"] {
            Value::String(s) if s == "U" => Case::Upper,
            Value::Bool(false) => Case::Keep,
            _ => opts.case,
        };
        if let Some(s) = p["replace_space"].as_str() {
            opts.space = s;
        }
        if let Some(s) = p["replace_other"].as_str() {
            opts.other = s;
        }
        if let Some(b) = p["delete_repeat_replace"].as_bool() {
            opts.dedupe = b;
        }
        let text = case["input"]["text"].as_str().unwrap();
        assert_eq!(
            translit(text, &opts),
            case["expected"].as_str().unwrap(),
            "{}",
            case["id"]
        );
        checked += 1;
    }
    assert!(checked >= 80, "cases checked: {checked}");
}

#[test]
fn seo_profile_keeps_case() {
    assert_eq!(
        translit("Кроссовки Nike Air", &Translit::seo("")),
        "KrossovkiNikeAir"
    );
    assert_eq!(
        translit("Кроссовки Nike Air", &Translit::seo("-")),
        "Krossovki-Nike-Air"
    );
    assert_eq!(translit("Щука", &Translit::seo("")), "SHCHuka");
    assert_eq!(slug("Объём"), "obyem");
}
