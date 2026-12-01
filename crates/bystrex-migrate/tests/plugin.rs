#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate plugin`: parsing `init.php` without execution and the draft plugin.

use bystrex_migrate::plugin::{analyze, PluginError, Target, MAX_SOURCE};
use bystrex_migrate::plugin_draft::{draft, markdown};

fn fixture() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/legacy/plugin/init.php"
    );
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn handlers_map_to_bystrex_events_with_bodies() {
    let src = fixture();
    let a = analyze(&src).unwrap();
    let seen: Vec<_> = a
        .handlers
        .iter()
        .map(|h| {
            (
                h.line,
                h.event.as_str(),
                h.bystrex,
                h.body.is_some(),
                h.param.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                8,
                "OnBeforeIBlockElementUpdate",
                Some("before:element.save"),
                true,
                "arFields"
            ),
            (
                9,
                "OnAfterIBlockElementAdd",
                Some("after:element.save"),
                true,
                "arFields"
            ),
            (10, "OnPageStart", None, true, "arFields"),
            (
                13,
                "OnSaleOrderPaid",
                Some("after:order.paid"),
                true,
                "event"
            ),
        ]
    );
    assert_eq!(
        a.handlers[0].target,
        Target::Method {
            class: "CatalogGuard".into(),
            method: "checkPrice".into()
        }
    );
    assert_eq!(
        a.handlers[1].target,
        Target::Function {
            name: "notifyManager".into()
        }
    );
    assert_eq!(a.handlers[2].target, Target::Closure);
    assert_eq!(
        a.handlers[3].target,
        Target::Method {
            class: "OrderHooks".into(),
            method: "paid".into()
        }
    );
}

#[test]
fn api_calls_blockers_and_includes() {
    let a = analyze(&fixture()).unwrap();
    let calls: Vec<_> = a.calls.iter().map(|c| (c.php.as_str(), c.js)).collect();
    for expected in [
        (
            "Bitrix\\Main\\EventManager::getInstance",
            Some("Bitrix.Main.EventManager.getInstance"),
        ),
        (
            "Bitrix\\Main\\Loader::includeModule",
            Some("Bitrix.Main.Loader.includeModule"),
        ),
        (
            "$APPLICATION->ThrowException",
            Some("APPLICATION.ThrowException"),
        ),
        ("CIBlockElement::GetList", Some("CIBlockElement.GetList")),
        ("CEvent::Send", Some("CEvent.Send")),
        ("CIBlockSection::GetNavChain", None),
    ] {
        assert!(
            calls.contains(&expected),
            "{expected:?} is not in {calls:?}"
        );
    }
    assert!(!calls
        .iter()
        .any(|(php, _)| php.contains("OrderHooks") || php.contains("Fetch")));
    let blockers: Vec<_> = a.blockers.iter().map(|b| (b.line, b.what)).collect();
    assert_eq!(
        blockers,
        [
            (36, "direct SQL"),
            (40, "file operations"),
            (51, "network request"),
            (52, "network request"),
        ]
    );
    assert_eq!(a.includes.len(), 1);
    assert_eq!(a.includes[0].line, 6);
}

#[test]
fn draft_keeps_handlers_and_php_only_in_comments() {
    let src = fixture();
    let a = analyze(&src).unwrap();
    let js = draft("local/php_interface/init.php", &src, &a, &|_| true);
    assert!(js.starts_with("// @ts-check\n"), "{js}");
    assert!(js.contains(
        "AddEventHandler(\"iblock\", \"OnBeforeIBlockElementUpdate\", function (arFields) {"
    ));
    assert!(js.contains("AddEventHandler(\"sale\", \"OnSaleOrderPaid\", function (event) {"));
    assert!(
        js.contains("  //| public static function paid($event)"),
        "{js}"
    );
    // Without an equivalent: only a comment, no subscription.
    assert!(js.contains("Bystrex has no main/OnPageStart event"));
    assert!(!js.contains("\"OnPageStart\""));
    // Every line is a comment, a subscription line or its end.
    for line in js.lines() {
        let t = line.trim_start();
        assert!(
            t.is_empty() || t.starts_with("//") || t.starts_with("AddEventHandler(") || t == "});",
            "{line}"
        );
    }
    let summary = a.summary(&js);
    assert_eq!(summary.handlers, 4);
    assert_eq!(summary.handlers_without_event, 1);
    assert_eq!(summary.calls_missing, 1);
    assert_eq!(summary.blockers, 4);
    assert_eq!(summary.migrate_marks, 4 + 1 + 1 + 4);
    let md = markdown(
        "local/php_interface/init.php",
        "local/php_interface/init.js",
        &a,
        &summary,
    );
    assert!(md.contains("- [ ] line 8: `CatalogGuard::checkPrice` on iblock/OnBeforeIBlockElementUpdate → `before:element.save`"), "{md}");
    assert!(md.contains("Task for the AI agent"));
}

/// Attack: PHP text with a JS line separator does not become draft code.
#[test]
fn php_text_cannot_escape_comment() {
    let src = "<?php\nAddEventHandler('iblock', 'OnAfterIBlockElementAdd', 'h');\n\
               function h($a) {\n  // \u{2028}globalThis.pwned = 1;\r bystrex.on('x')\n}\n";
    let a = analyze(src).unwrap();
    let js = draft("init.php\u{2029}alert(1)", src, &a, &|_| true);
    for line in js.split(['\n', '\r', '\u{2028}', '\u{2029}']) {
        let t = line.trim_start();
        assert!(
            t.is_empty() || t.starts_with("//") || t.starts_with("AddEventHandler(") || t == "});",
            "a line outside a comment: {line:?}"
        );
    }
}

/// Attack: a malicious module or event in a literal does not break the JS string.
#[test]
fn hostile_module_name_is_escaped() {
    let src = "<?php AddEventHandler(\"x\\\"); evil(); //\", 'OnAfterIBlockElementAdd', 'h');";
    let a = analyze(src).unwrap();
    let js = draft("init.php", src, &a, &|_| true);
    let line = js
        .lines()
        .find(|l| l.starts_with("AddEventHandler("))
        .unwrap();
    assert_eq!(line, "AddEventHandler(\"x\\\"); evil(); //\", \"OnAfterIBlockElementAdd\", function (arFields) {");
}

/// Attack: a huge file and deep nesting do not crash the parser.
#[test]
fn oversized_and_deep_sources_are_safe() {
    let big = format!("<?php {}", " ".repeat(MAX_SOURCE));
    assert!(matches!(analyze(&big), Err(PluginError::TooLarge)));
    let deep = format!("<?php f{}{};", "(".repeat(200_000), ")".repeat(200_000));
    analyze(&deep).unwrap();
    let unclosed = "<?php $x = <<<EOT\ntext without an end\n";
    assert!(matches!(analyze(unclosed), Err(PluginError::Lex(_))));
}

/// An event of a disabled module is not subscribed, otherwise the draft would not load.
#[test]
fn disabled_module_events_stay_comments() {
    let src = fixture();
    let a = analyze(&src).unwrap();
    let js = draft("init.php", &src, &a, &|event| !event.contains("order"));
    assert!(!js.contains("\"OnSaleOrderPaid\""), "{js}");
    assert!(js.contains("which is disabled on the site"));
    assert!(js.contains("AddEventHandler(\"iblock\", \"OnAfterIBlockElementAdd\""));
}

/// An event name in a different case gets the canonical name in the draft.
#[test]
fn event_names_are_case_insensitive() {
    let src = "<?php AddEventHandler('IBLOCK', 'onafteriblockelementadd', 'h');";
    let a = analyze(src).unwrap();
    assert_eq!(a.handlers[0].event, "OnAfterIBlockElementAdd");
    assert_eq!(a.handlers[0].bystrex, Some("after:element.save"));
}
