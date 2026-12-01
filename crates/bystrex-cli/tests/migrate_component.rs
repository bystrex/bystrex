#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate template <custom component folder>`: without the exporter, from a copy
//! of the previous site's `/local/`, a draft `component.js` and templates next to it.

use std::path::Path;
use std::process::Command;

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

const TEMPLATE: &str = "<?php foreach ($arResult[\"ITEMS\"] as $arItem): ?>\n<b><?= $arItem[\"NAME\"] ?></b>\n<?php endforeach; ?>\n";

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn component_folder_and_its_templates_are_converted() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    let old = tmp.path().join("old/local");
    let comp = old.join("components/acme/promo");
    write(&comp.join("class.php"), "<?php\nclass AcmePromo extends CBitrixComponent {\n    public function executeComponent() { $this->IncludeComponentTemplate(); }\n}\n");
    write(&comp.join("templates/.default/template.php"), TEMPLATE);
    write(&comp.join("templates/big/template.php"), TEMPLATE);
    let wide = old.join("templates/main/components/acme/promo/wide");
    write(&wide.join("template.php"), TEMPLATE);

    let (code, out) = bystrex(&site, &["migrate", "template", comp.to_str().unwrap()]);
    assert_eq!(code, Some(1), "{out}");
    let js =
        std::fs::read_to_string(site.join("local/components/acme/promo/component.js")).unwrap();
    assert!(js.contains("executeComponent"), "{js}");
    for tpl in [".default", "big"] {
        let html = site.join(format!(
            "local/components/acme/promo/templates/{tpl}/template.html"
        ));
        assert!(html.is_file(), "{tpl}: {out}");
    }
    // A custom component template inside the site template goes under its own namespace.
    let (_, out) = bystrex(&site, &["migrate", "template", wide.to_str().unwrap()]);
    let html = site.join("local/templates/main/components/acme/promo/wide/template.html");
    assert!(html.is_file(), "{out}");
    assert!(!site
        .join("local/templates/main/components/bx/promo")
        .exists());

    // The draft loads and is checked.
    let (_, out) = bystrex(&site, &["check", "--json"]);
    let check: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(check["errors"], 0, "{out}");

    // A repeat does not overwrite work in progress.
    let (_, out) = bystrex(&site, &["migrate", "template", comp.to_str().unwrap()]);
    assert!(out.contains("already exists"), "{out}");
}

/// Attack: a component in the core namespace or with an invalid name is not written.
#[test]
fn core_namespace_and_bad_names_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(bystrex(tmp.path(), &["init", "site"]).0, Some(0));
    let site = tmp.path().join("site");
    for ns in ["bx", "bitrix", "Acme"] {
        let comp = tmp.path().join(format!("old/local/components/{ns}/menu"));
        write(&comp.join("component.php"), "<?php");
        let (code, out) = bystrex(&site, &["migrate", "template", comp.to_str().unwrap()]);
        assert_ne!(code, Some(0), "{ns}: {out}");
        assert!(out.contains("namespace"), "{ns}: {out}");
    }
    assert!(!site.join("local/components").exists());
}
