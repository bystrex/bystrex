use std::path::PathBuf;

use serde_json::Value;

use super::*;

fn entity(v: &Value) -> SeoEntity<'_> {
    let s = |k: &str| v[k].as_str().unwrap_or("");
    SeoEntity {
        name: s("Name"),
        code: s("Code"),
        preview_text: s("PreviewText"),
        detail_text: s("DetailText"),
    }
}

/// All `seo_template` cases from `fixtures/compat/seo-cases.json`.
#[test]
fn matches_reference_cases() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/seo-cases.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for case in cases.iter().filter(|c| c["kind"] == "seo_template") {
        let ctx = &case["input"]["context"];
        let data = SeoData {
            this: entity(&ctx["this"]),
            parent: ctx.get("parent").map(entity),
            iblock: entity(&ctx["iblock"]),
            sections: ctx["sections"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect(),
            props: ctx["this.property"].as_object(),
        };
        let template = case["input"]["template"].as_str().unwrap();
        // An exception during evaluation: the page outputs an empty string.
        let expected = case["expected"].as_str().unwrap_or("");
        let got = SeoTemplate::parse(template).render(&data);
        if got != expected {
            failures.push(format!(
                "{}: {template:?}\n  expected {expected:?}\n  got {got:?}",
                case["id"]
            ));
        }
        checked += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked >= 90, "cases checked: {checked}");
}
