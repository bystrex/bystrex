use std::path::PathBuf;

use serde_json::Value;

use super::*;

/// `url_template` cases from `fixtures/compat/seo-cases.json`.
#[test]
fn matches_reference_cases() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/seo-cases.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut checked = 0;
    for case in cases.iter().filter(|c| c["kind"] == "url_template") {
        let input = &case["input"];
        let s = |k: &str| input[k].as_str().unwrap_or("");
        let path: Vec<&str> = input["section_path"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        let id = input["id"].as_i64();
        let kind = if s("page") == "section" {
            MaskKind::Section
        } else {
            MaskKind::Element
        };
        let mut vars = MaskVars {
            site_dir: s("site_dir"),
            server_name: s("server_name"),
            iblock_type_id: s("iblock_type_id"),
            iblock_id: input["iblock_id"].as_i64(),
            iblock_code: s("iblock_code"),
            external_id: s("external_id"),
            section_code: path.last().copied().unwrap_or(""),
            section_path: &path,
            ..MaskVars::default()
        };
        if kind == MaskKind::Section {
            vars.section_id = id;
            vars.section_code = s("code");
        } else {
            vars.element_id = id;
            vars.element_code = s("code");
        }
        let mask = UrlMask::parse(s("template"), kind);
        assert_eq!(
            mask.render(&vars),
            case["expected"].as_str().unwrap(),
            "{}",
            case["id"]
        );
        checked += 1;
    }
    assert!(checked >= 20, "cases checked: {checked}");
}

#[test]
fn renders_element_mask() {
    let mask = UrlMask::parse(
        "#SITE_DIR#/news/#SECTION_CODE_PATH#/#ELEMENT_CODE#/",
        MaskKind::Element,
    );
    let vars = MaskVars {
        section_path: &["company", "2026"],
        element_code: "otkrytie",
        ..MaskVars::default()
    };
    assert_eq!(mask.render(&vars), "/news/company/2026/otkrytie/");
    assert!(mask.problems().is_empty());
}

#[test]
fn id_means_section_in_section_mask() {
    let mask = UrlMask::parse("#SITE_DIR#/c/#ID#/", MaskKind::Section);
    let vars = MaskVars {
        site_dir: "/shop",
        section_id: Some(7),
        element_id: Some(9),
        ..MaskVars::default()
    };
    assert_eq!(mask.render(&vars), "/shop/c/7/");
}

#[test]
fn path_is_decoded_for_routing() {
    let mask = UrlMask::parse("/c/#ELEMENT_CODE#/", MaskKind::Element);
    let vars = MaskVars {
        element_code: "обувь 1",
        ..MaskVars::default()
    };
    assert_eq!(mask.render_path(&vars), "/c/обувь 1/");
    assert_eq!(
        UrlMask::parse("c/#ID#", MaskKind::Element).render(&MaskVars::default()),
        "/c/"
    );
}

#[test]
fn reports_what_the_old_system_skipped() {
    let mask = UrlMask::parse("/x/#ELEMENT_NAME#/", MaskKind::Element);
    assert_eq!(mask.render(&MaskVars::default()), "/x/#ELEMENT_NAME#/");
    assert_eq!(mask.problems().len(), 1);
    assert_eq!(
        UrlMask::parse("/x/#ELEMENT_CODE#/", MaskKind::Section)
            .problems()
            .len(),
        1
    );
    assert!(UrlMask::parse(" ", MaskKind::List).problems()[0].contains("empty"));
}

/// Open redirect: the browser takes `//host` and `/\host` to another site.
#[test]
fn redirects_stay_on_site() {
    for ok in ["/", "/news/", "/bitrix/admin/?a=1"] {
        assert!(local_path(ok), "{ok}");
    }
    for bad in [
        "//evil.example/",
        "/\\evil.example/",
        "https://evil.example/",
        "evil",
        "/a\\b",
        "/a\nLocation: x",
    ] {
        assert!(!local_path(bad), "{bad:?}");
    }
    assert_eq!(same_site_path("//evil.example/x"), "/evil.example/x");
    assert_eq!(same_site_path("/\\/evil"), "/evil");
    assert_eq!(same_site_path("/feedback/"), "/feedback/");
}
