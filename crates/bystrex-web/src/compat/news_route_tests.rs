#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/compat/template-data.json"
    ))
    .unwrap();
    let data: Value = serde_json::from_str(&text).unwrap();
    data["components"]["news"].clone()
}

fn split(request: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = request.split_once('?').unwrap_or((request, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (k.to_owned(), v.to_owned())
        })
        .collect();
    (path.to_owned(), query)
}

#[test]
fn fixture_cases() {
    let news = fixture();
    let base = news["params"].as_object().unwrap().clone();
    for case in news["cases"].as_array().unwrap() {
        let request = case["request"].as_str().unwrap();
        let mut params = base.clone();
        if case["sef"] == json!(false) {
            params.insert("SEF_MODE".into(), json!("N"));
        }
        if request.contains("q=") {
            params.insert("USE_SEARCH".into(), json!("Y"));
        }
        if request.contains("rss=") {
            params.insert("USE_RSS".into(), json!("Y"));
        }
        let (path, query) = split(request);
        let mut route = route(&params, &path, &query);
        // The sample database has section `akcii/leto` and element `akciya-skidki-2026`.
        let found: Vec<bool> = route
            .candidates
            .iter()
            .map(|(page, vars)| match *page {
                "detail" => vars.get("ELEMENT_CODE") == Some(&json!("akciya-skidki-2026")),
                "news" | "search" | "rss" => true,
                _ => ["akcii", "leto"].contains(
                    &vars
                        .get("SECTION_CODE")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ),
            })
            .collect();
        route.settle(&found);
        assert_eq!(
            route.page.map(Value::from).unwrap_or(Value::Null),
            case["page"],
            "{request}"
        );
        if let Some(result) = case.get("result") {
            assert_eq!(route.result(), *result, "{request}");
        }
        if let Some(vars) = case.get("result_VARIABLES") {
            assert_eq!(Value::Object(route.variables.clone()), *vars, "{request}");
        }
    }
}

#[test]
fn default_templates_and_ambiguity() {
    let params = json!({"SEF_MODE": "Y", "SEF_FOLDER": "/news/", "USE_RSS": "Y"});
    let params = params.as_object().unwrap();
    let r = route(params, "/news/15/", &[]);
    assert_eq!(r.page, Some("detail"));
    assert_eq!(r.variables["ELEMENT_ID"], "15");
    let r = route(params, "/news/3/rss/", &[]);
    assert_eq!(r.page, Some("rss_section"));
    assert_eq!(route(params, "/news/rss/", &[]).page, Some("rss"));
    assert_eq!(route(params, "/news/index.php", &[]).page, Some("news"));
    assert_eq!(route(params, "/news/a/b/", &[]).page, None);
    // A page outside its folder: the list.
    assert_eq!(route(params, "/other/", &[]).page, Some("news"));
    // RSS and search are off: they have no addresses, the search template is empty.
    let off = json!({"SEF_MODE": "Y", "SEF_FOLDER": "/news/"});
    let mut r = route(off.as_object().unwrap(), "/news/rss/", &[]);
    assert_eq!(r.url_templates.get("rss"), None);
    assert_eq!(r.url_templates["search"], "");
    // Here `rss` is an element number; there is no such element.
    assert_eq!(r.page, Some("detail"));
    r.settle(&[false]);
    assert_eq!(r.page, None);
    // The only candidate has no record: no address.
    let mut r = route(off.as_object().unwrap(), "/news/15/", &[]);
    r.settle(&[false]);
    assert_eq!(r.page, None);

    let params = json!({"SEF_MODE": "Y", "SEF_FOLDER": "/news/", "SEF_URL_TEMPLATES": {
        "section": "#SECTION_CODE_PATH#/", "detail": "#SECTION_CODE_PATH#/#ELEMENT_CODE#/"}});
    let mut r = route(params.as_object().unwrap(), "/news/a/b/", &[]);
    assert_eq!(r.candidates.len(), 2);
    assert_eq!(r.page, Some("detail"));
    r.settle(&[false, true]);
    assert_eq!(r.page, Some("section"));
    assert_eq!(r.variables["SECTION_CODE_PATH"], "a/b");
    assert_eq!(r.variables["SECTION_CODE"], "b");
    assert_eq!(r.variables["ELEMENT_CODE"], "");
    let mut r = route(params.as_object().unwrap(), "/news/a/b/", &[]);
    r.settle(&[false, false]);
    assert_eq!(r.page, None);
}

#[test]
fn hostile_paths_and_folders() {
    let params = json!({"SEF_MODE": "Y", "SEF_FOLDER": "/news/"});
    let params = params.as_object().unwrap();
    for bad in [
        "/news/<script>/",
        "/news/a\"b/",
        "/news/x&y/",
        "/news/../",
        "/news//",
    ] {
        assert_eq!(route(params, bad, &[]).page, None, "{bad}");
    }
    let long = format!("/news/{}/", "a/".repeat(5000));
    assert_eq!(route(params, &long, &[]).page, None);
    for bad in ["news/", "/a/../b/", "//evil/", "/a\"/", "/a?b/", ""] {
        assert_eq!(sef_folder(bad), None, "{bad}");
    }
    assert_eq!(sef_folder("/news").as_deref(), Some("/news/"));
    // Without SEF: a value with markup does not become a variable, addresses are escaped.
    let plain = json!({"SEF_MODE": "N", "VARIABLE_ALIASES": {"ELEMENT_ID": "id"}});
    let plain = plain.as_object().unwrap();
    let q = |k: &str, v: &str| vec![(k.to_owned(), v.to_owned())];
    let r = route(plain, "/n\"/", &q("id", "<b>"));
    assert_eq!(r.page, Some("news"));
    assert_eq!(r.url_templates["detail"], "/n&quot;/?id=#ELEMENT_ID#");
    let r = route(plain, "/n/", &q("id", "7"));
    assert_eq!(r.page, Some("detail"));
    assert_eq!(r.variables["ELEMENT_ID"], "7");
    assert_eq!(
        r.url_templates["rss_section"],
        "/n/?SECTION_ID=#SECTION_ID#&amp;rss=y"
    );
}
