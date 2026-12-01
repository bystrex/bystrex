#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Site component (`bystrex.component`): arParams → arResult in the sandbox,
//! with data through host functions and the synchronous handler time limit.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bystrex_core::config::ModulesConfig;
use bystrex_js::{load_components, load_source, Host, Limits, NoHost, Plugin, PluginError};
use serde_json::{json, Value};

struct Items;

impl Host for Items {
    fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "iblock.list" => {
                let all = [
                    json!({"ID": 1, "NAME": "Promotion"}),
                    json!({"ID": 2, "NAME": "Discount"}),
                ];
                let limit = args["limit"].as_u64().unwrap_or(10) as usize;
                Ok(Value::Array(all.into_iter().take(limit).collect()))
            }
            _ => Err(format!("{method}: no")),
        }
    }
}

fn limits() -> Limits {
    Limits {
        sync: Duration::from_millis(100),
        after: Duration::from_millis(200),
        load: Duration::from_millis(300),
        memory: 16 * 1024 * 1024,
    }
}

fn load(source: &str) -> Result<Plugin, PluginError> {
    load_source(
        "local/components/acme/promo/component.js",
        source,
        &ModulesConfig::default(),
        Arc::new(Items),
        limits(),
    )
}

#[tokio::test]
async fn component_builds_ar_result_from_params_and_data() {
    let plugin = load(
        r#"// @ts-check
        bystrex.component(async (arParams) => {
          const items = await bystrex.iblock.list({ iblock: "promo", limit: Number(arParams.COUNT) });
          return { ITEMS: items, TITLE: arParams.TITLE ?? "" };
        });"#,
    )
    .unwrap();
    assert!(plugin.component);
    let result = plugin
        .component(&json!({"COUNT": "1", "TITLE": "Promotions"}))
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({"ITEMS": [{"ID": 1, "NAME": "Promotion"}], "TITLE": "Promotions"})
    );
    // A plugin without a component cannot be called as a component.
    let plain = load("bystrex.log('no component');").unwrap();
    assert!(!plain.component);
    assert!(plain.component(&json!({})).await.is_err());
}

#[tokio::test]
async fn component_errors_are_reported_not_fatal() {
    let twice = load("bystrex.component(() => ({})); bystrex.component(() => ({}));");
    assert!(twice.err().unwrap().message.contains("already declared"));
    assert!(load("bystrex.component('x');").is_err());
    let not_object = load("bystrex.component(() => [1, 2]);").unwrap();
    let error = not_object.component(&json!({})).await.unwrap_err();
    assert!(error.contains("arResult object"), "{error}");
    let throws = load("bystrex.component(() => { throw new Error('broken'); });").unwrap();
    assert!(throws
        .component(&json!({}))
        .await
        .unwrap_err()
        .contains("broken"));
    // After an error the component keeps working.
    let flaky = load(
        "let n = 0; bystrex.component(() => { n += 1; if (n === 1) throw new Error('once'); return { n }; });",
    )
    .unwrap();
    assert!(flaky.component(&json!({})).await.is_err());
    assert_eq!(flaky.component(&json!({})).await.unwrap(), json!({"n": 2}));
}

/// Attack: a hung component is interrupted by time instead of holding the page.
#[tokio::test]
async fn hanging_component_is_interrupted() {
    let plugin = load("bystrex.component(() => { for (;;) {} });").unwrap();
    let started = Instant::now();
    let error = plugin.component(&json!({})).await.unwrap_err();
    assert!(error.contains("aborted"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// Components from the site directory: only with valid names and a declared component.
#[test]
fn components_are_loaded_from_their_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = tmp.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "local/components/acme/promo/component.js",
        "bystrex.component(() => ({}));",
    );
    write(
        "local/components/acme/silent/component.js",
        "bystrex.log('x');",
    );
    write(
        "local/components/acme/only.template/templates/.default/template.html",
        "x",
    );
    write(
        "local/components/bx/menu/component.js",
        "bystrex.component(() => ({}));",
    );
    write(
        "local/components/Acme/promo/component.js",
        "bystrex.component(() => ({}));",
    );
    let (loaded, errors) = load_components(
        tmp.path(),
        &ModulesConfig::default(),
        Arc::new(NoHost),
        limits(),
    );
    let names: Vec<_> = loaded.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["acme:promo"]);
    let files: Vec<_> = errors.iter().map(|e| e.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "local/components/Acme/promo/component.js",
            "local/components/acme/silent/component.js",
            "local/components/bx/menu/component.js",
        ],
        "{errors:?}"
    );
}
