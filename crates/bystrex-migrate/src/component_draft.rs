//! Draft of a custom component: `component.php` or `class.php` of the previous site →
//! `local/components/<namespace>/<name>/component.js` with `bystrex.component`.
//! The component logic is not translated: the whole PHP goes into the function body
//! as `//|` lines, and MIGRATE marks say what to rewrite. In the same way a template's
//! `result_modifier.php` becomes `result_modifier.js`.

use std::fmt::Write as _;

use crate::plugin::Analysis;
use crate::plugin_draft::{comment_body, marks, safe, MAX_FILE_LINES};

/// Lines of the Bitrix file preamble that are not needed in JS.
fn boilerplate(line: &str) -> bool {
    let t = line.trim();
    matches!(t, "<?php" | "<?" | "?>") || (t.contains("B_PROLOG_INCLUDED") && t.contains("die"))
}

/// Draft `component.js` from parsing `file` (`component.php`/`class.php`).
pub fn draft(file: &str, src: &str, analysis: &Analysis) -> String {
    let file = safe(file);
    let class = file.ends_with("class.php");
    let mut out = String::new();
    let _ = writeln!(out, "// @ts-check");
    let _ = writeln!(out, "// Component draft from {file}.");
    let _ = writeln!(
        out,
        "// The function gets the call parameters `arParams` and returns the `arResult` object"
    );
    let _ = writeln!(
        out,
        "// for the `templates/<template>/template.html` template. The original PHP is in the `//|` lines."
    );
    let logic = if class {
        "the logic is in the class's executeComponent() method"
    } else {
        "component logic"
    };
    let _ = writeln!(
        out,
        "// MIGRATE: {file} — {logic}: rewrite the PHP below in JS with the API from bystrex.d.ts; \
         `$arResult` is the object the function returns; `$this->IncludeComponentTemplate()` \
         is not needed — the template renders by itself"
    );
    hints(&mut out, &file, analysis);
    out.push('\n');
    let _ = writeln!(out, "bystrex.component(async function (arParams) {{");
    let _ = writeln!(out, "  const arResult = {{}};");
    body(&mut out, src);
    let _ = writeln!(out, "  return arResult;");
    let _ = writeln!(out, "}});");
    out
}

/// Draft `result_modifier.js` from the template folder's `result_modifier.php`.
pub fn modifier(file: &str, src: &str, analysis: &Analysis) -> String {
    let file = safe(file);
    let mut out = String::new();
    let _ = writeln!(out, "// @ts-check");
    let _ = writeln!(out, "// Draft from {file}.");
    let _ = writeln!(
        out,
        "// The function edits `arResult` before the template: it changes the object in place or returns"
    );
    let _ = writeln!(out, "// a new one. The original PHP is in the `//|` lines.");
    let _ = writeln!(
        out,
        "// MIGRATE: {file} — result_modifier.php logic: rewrite the PHP below in JS with the API from \
         bystrex.d.ts; `$arResult[\"KEY\"]` → `arResult.KEY`"
    );
    hints(&mut out, &file, analysis);
    out.push('\n');
    let _ = writeln!(
        out,
        "bystrex.resultModifier(async function (arResult, arParams) {{"
    );
    body(&mut out, src);
    let _ = writeln!(out, "  return arResult;");
    let _ = writeln!(out, "}});");
    out
}

/// Marks about subscriptions, non-portable places and hints on API calls.
fn hints(out: &mut String, file: &str, analysis: &Analysis) {
    if !analysis.handlers.is_empty() {
        let _ = writeln!(
            out,
            "// MIGRATE: {file} — the file has event subscriptions ({}): \
             move them to local/php_interface/",
            analysis.handlers.len()
        );
    }
    marks(out, file, analysis);
    for c in analysis.calls.iter() {
        if let Some(js) = c.js {
            let _ = writeln!(out, "// {file}:{} — `{}` → `{js}`", c.line, safe(&c.php));
        }
    }
}

/// The original PHP without the preamble, as `//|` lines inside the function.
fn body(out: &mut String, src: &str) {
    let lines: Vec<&str> = src.lines().filter(|l| !boilerplate(l)).collect();
    comment_body(out, Some(&lines.join("\n")), "  ", MAX_FILE_LINES);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn php_goes_to_comments_and_cannot_break_out() {
        let src = "<?php\nif (!defined(\"B_PROLOG_INCLUDED\") || B_PROLOG_INCLUDED !== true) die();\n\
                   $arResult['X'] = 1;\u{2028}bystrex.evil();\n$this->IncludeComponentTemplate();\n";
        let analysis = crate::plugin::analyze(src).unwrap();
        let js = draft(
            "legacy/local/components/acme/promo/component.php\nevil()",
            src,
            &analysis,
        );
        assert!(
            js.contains("bystrex.component(async function (arParams) {"),
            "{js}"
        );
        assert!(
            js.contains("  //| $arResult['X'] = 1; bystrex.evil();"),
            "{js}"
        );
        assert!(!js.contains("B_PROLOG_INCLUDED"), "{js}");
        assert!(!js.contains('\u{2028}'));
        // No PHP line became code: everything outside the wrapper is comments.
        for line in js.lines() {
            let t = line.trim_start();
            assert!(
                t.is_empty()
                    || t.starts_with("//")
                    || matches!(
                        t,
                        "bystrex.component(async function (arParams) {"
                            | "const arResult = {};"
                            | "return arResult;"
                            | "});"
                    ),
                "{line}"
            );
        }
    }

    #[test]
    fn modifier_draft_keeps_php_in_comments() {
        let src = "<?php\nforeach ($arResult[\"ITEMS\"] as &$item) {\n    $item[\"NAME\"] = ToUpper($item[\"NAME\"]);\n}\n";
        let analysis = crate::plugin::analyze(src).unwrap();
        let js = modifier("result_modifier.php", src, &analysis);
        assert!(js.contains("bystrex.resultModifier(async function (arResult, arParams) {"));
        assert!(
            js.contains("  //| foreach ($arResult[\"ITEMS\"] as &$item) {"),
            "{js}"
        );
        assert!(js.contains("// MIGRATE: result_modifier.php"), "{js}");
        assert!(!js.contains("<?php"));
    }
}
