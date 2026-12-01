#![allow(clippy::unwrap_used, clippy::expect_used)]
//! A custom component of the previous site from `code` records: a draft
//! `component.js` and a template next to it; the site loads them and `bystrex check` is clean.

use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};

fn bystrex(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), text)
}

const COMPONENT: &str = r#"<?php
if (!defined("B_PROLOG_INCLUDED") || B_PROLOG_INCLUDED !== true) die();
$res = CIBlockElement::GetList(["SORT" => "ASC"], ["IBLOCK_CODE" => "news"], false, ["nTopCount" => $arParams["COUNT"]]);
while ($row = $res->GetNext()) {
    $arResult["ITEMS"][] = $row;
}
$this->IncludeComponentTemplate();
"#;

const TEMPLATE: &str = r#"<?php foreach ($arResult["ITEMS"] as $arItem): ?>
<b><?= $arItem["NAME"] ?></b>
<?php endforeach; ?>
"#;

const MODIFIER: &str = "<?php\n$arResult[\"TITLE\"] = ToUpper($arParams[\"TITLE\"]);\n";

fn code(path: &str, text: &str) -> Value {
    json!({ "kind": "code", "path": path, "text": text })
}

#[test]
fn own_component_is_converted_next_to_its_copy() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    let records = vec![
        code("/local/components/acme/promo/component.php", COMPONENT),
        code(
            "/local/components/acme/promo/templates/.default/template.php",
            TEMPLATE,
        ),
        code(
            "/local/components/acme/promo/.parameters.php",
            "<?php $arComponentParameters = [];",
        ),
        code(
            "/local/templates/main/components/acme/promo/wide/template.php",
            TEMPLATE,
        ),
        // Attack: a component in the core namespace does not override it.
        code(
            "/local/templates/main/components/acme/promo/wide/result_modifier.php",
            MODIFIER,
        ),
        code("/local/components/bx/menu/component.php", "<?php"),
        code("/local/components/bitrix/news.list/component.php", "<?php"),
        code(
            "/local/components/acme/promo/templates/.hidden/template.php",
            TEMPLATE,
        ),
    ];
    let doc = json!({ "manifest": { "format": 1, "source": "synthetic" }, "records": records });
    std::fs::write(site.join("export.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let (status, out) = bystrex(&site, &["import", "export.json"]);
    assert_eq!(status, Some(0), "{out}");
    assert!(out.contains("Component acme:promo"), "{out}");
    assert!(out.contains("move it by hand"), "{out}");

    let js =
        std::fs::read_to_string(site.join("local/components/acme/promo/component.js")).unwrap();
    assert!(
        js.contains("bystrex.component(async function (arParams) {"),
        "{js}"
    );
    assert!(
        js.contains("CIBlockElement::GetList` → `CIBlockElement.GetList`"),
        "{js}"
    );
    let html = site.join("local/components/acme/promo/templates/.default/template.html");
    assert!(std::fs::read_to_string(&html)
        .expect(&out)
        .contains("arResult.ITEMS"));
    let wide = site.join("local/templates/main/components/acme/promo/wide/template.html");
    assert!(wide.is_file(), "{out}");
    let modifier = site.join("local/templates/main/components/acme/promo/wide/result_modifier.js");
    let modifier = std::fs::read_to_string(&modifier).expect(&out);
    assert!(modifier.contains("bystrex.resultModifier("), "{modifier}");
    assert!(!site.join("local/components/bx").exists());
    assert!(!site.join("local/components/bitrix").exists());
    assert!(!site
        .join("local/components/acme/promo/templates/.hidden")
        .exists());
    let notes = std::fs::read_to_string(site.join("MIGRATION.md")).unwrap();
    assert!(
        notes.contains("local/components/acme/promo/component.js"),
        "{notes}"
    );

    // A page with the component passes the check; the draft's MIGRATE places are warnings.
    std::fs::write(
        site.join("pages/promo.html"),
        "---\ntitle: Promotions\n---\n{{ block(\"acme:promo\", COUNT=\"3\") }}",
    )
    .unwrap();
    let (_, out) = bystrex(&site, &["check", "--json"]);
    let check: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(check["errors"], 0, "{out}");
    let marks = check["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "BX806" && d["file"] == "local/components/acme/promo/component.js")
        .count();
    assert_eq!(marks, js.matches("// MIGRATE:").count(), "{out}");
    let file = "local/templates/main/components/acme/promo/wide/result_modifier.js";
    let marks = check["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "BX806" && d["file"] == file)
        .count();
    assert_eq!(marks, modifier.matches("// MIGRATE:").count(), "{out}");

    // A repeated import does not overwrite a draft that is being edited.
    std::fs::write(
        site.join("local/components/acme/promo/component.js"),
        "bystrex.component(() => ({ ITEMS: [] }));",
    )
    .unwrap();
    let (_, out) = bystrex(&site, &["import", "export.json"]);
    assert!(out.contains("component.js already exists"), "{out}");
}
