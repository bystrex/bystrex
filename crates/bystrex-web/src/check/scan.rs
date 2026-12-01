//! Line-by-line scan of theme template text: places `bystrex migrate template`
//! did not translate (BX507) and calls of nonexistent blocks (BX508). The latter
//! is found even in a branch the trial render does not execute.

use std::path::Path;

use bystrex_core::Diagnostic;

use crate::blocks::BLOCKS;

pub(super) fn scan(theme: &Path, rel: &str, names: &[String], diagnostics: &mut Vec<Diagnostic>) {
    for name in names {
        let Ok(text) = std::fs::read_to_string(theme.join(name)) else {
            continue;
        };
        let file = format!("{rel}/{name}");
        for (i, line) in text.lines().enumerate() {
            let at_line = u32::try_from(i + 1).ok();
            if let Some(at) = line.find("{# MIGRATE:") {
                let note = line[at + 8..].split("#}").next().unwrap_or_default().trim();
                diagnostics.push(
                    Diagnostic::warning("BX507", file.clone(), format!("not migrated: {note}"))
                        .at_line(at_line)
                        .with_hint("rewrite the place by hand and delete the MIGRATE comment"),
                );
            }
            for block in block_names(line) {
                // The trial render checks the custom component `acme:promo`.
                let known = bystrex_core::core_blocks::resolve(&block).is_some()
                    || bystrex_core::layout::own_component(&block).is_some();
                if !known {
                    diagnostics.push(
                        Diagnostic::warning(
                            "BX508",
                            file.clone(),
                            format!("no block \"{block}\": a page with it will not open"),
                        )
                        .at_line(at_line)
                        .with_hint(format!("available: {}", BLOCKS.join(", "))),
                    );
                }
            }
        }
    }
}

/// Literal names from `block("name", …)` calls in a line.
fn block_names(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = line[from..].find("block(").map(|i| i + from) {
        from = at + 6;
        let before = line[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            continue;
        }
        let rest = line[from..].trim_start();
        let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        if let Some(end) = rest[1..].find(quote) {
            out.push(rest[1..=end].to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::block_names;

    #[test]
    fn finds_literal_block_names_only() {
        assert_eq!(
            block_names("{{ block(\"bx:news.list\", A=1) }}{{ block( 'menu' ) }}"),
            ["bx:news.list", "menu"]
        );
        assert!(
            block_names("{% block content %}{{ my_block(\"x\") }}{{ block(name) }}").is_empty()
        );
    }
}
