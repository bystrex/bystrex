//! Static template analysis: references to infoblock
//! properties are checked against the schema, variables against the data the template receives.
//! Complements the trial render: finds errors in branches that do not run
//! on sample data.

use std::collections::{BTreeSet, HashSet};

use bystrex_core::Diagnostic;

use super::nearest;
use crate::site::Site;

/// A theme template and the data the site renders it with.
pub(super) struct Use {
    pub template: String,
    pub keys: Vec<String>,
    /// The infoblock whose elements the template sees.
    pub iblock: Option<usize>,
}

/// MiniJinja names available in any template.
const BUILTINS: &[&str] = &[
    "range",
    "dict",
    "debug",
    "namespace",
    "loop",
    "super",
    "self",
    "caller",
    "varargs",
    "kwargs",
];

/// Data of the `{{ block("…") }}` block beyond the page variables `request` and `site`.
fn block_keys(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "menu" => &["name", "items"],
        "iblock.filter" => &["filter"],
        "search" => &["url", "query"],
        "breadcrumbs" => &["items"],
        "form" => &["form", "fields", "errors", "done"],
        "iblock.list" => &["iblock", "elements"],
        "iblock.sections" => &["iblock", "sections"],
        "main.share" => &["handlers", "hide", "align", "error", "index"],
        // Templates with the Bitrix structure (`compat`), including after `bystrex migrate template`.
        "news.list" | "news.detail" => &[
            "arResult",
            "arParams",
            "templateFolder",
            "bx_component",
            "bx_edit",
        ],
        _ => return None,
    })
}

/// `{# … #}` comments are replaced with spaces: lines stay in place.
fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find("{#") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let end = tail.find("#}").map_or(tail.len(), |e| e + 2);
        out.extend(
            tail[..end]
                .chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' }),
        );
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Property codes from `….props.CODE`, `props["CODE"]` and `props['CODE']` with a string.
/// Dictionary methods (`props.items()`) do not count.
pub(super) fn prop_refs(source: &str) -> Vec<(u32, String)> {
    let text = strip_comments(source);
    let mut out = Vec::new();
    for (at, _) in text.match_indices("props") {
        if text[..at].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let rest = &text[at + "props".len()..];
        let code: String = if let Some(tail) = rest.strip_prefix('.') {
            let code: String = tail.chars().take_while(|c| is_ident(*c)).collect();
            if tail[code.len()..].trim_start().starts_with('(') {
                continue;
            }
            code
        } else if let Some(tail) = rest.strip_prefix('[') {
            let tail = tail.trim_start();
            let Some(quote) = tail.chars().next().filter(|q| *q == '"' || *q == '\'') else {
                continue;
            };
            tail[1..].chars().take_while(|c| *c != quote).collect()
        } else {
            continue;
        };
        if !code.is_empty() {
            let line = text[..at].matches('\n').count() + 1;
            out.push((u32::try_from(line).unwrap_or(u32::MAX), code));
        }
    }
    out
}

/// The line of the first mention of the name as a whole word.
fn first_line(source: &str, name: &str) -> Option<u32> {
    source.lines().enumerate().find_map(|(i, line)| {
        let found = line.match_indices(name).any(|(at, _)| {
            !line[..at].chars().next_back().is_some_and(is_ident)
                && !line[at + name.len()..].chars().next().is_some_and(is_ident)
        });
        found.then(|| u32::try_from(i + 1).unwrap_or(u32::MAX))
    })
}

pub(super) fn check(
    site: &Site,
    names: &[String],
    broken: &HashSet<String>,
    uses: &[Use],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let project = &site.project;
    let globals: Vec<&str> = site.env.globals().map(|(name, _)| name).collect();
    let all_keys: BTreeSet<&str> = uses
        .iter()
        .flat_map(|u| u.keys.iter().map(String::as_str))
        .collect();
    for name in names {
        let file = format!("{}/{name}", project.template_rel());
        if broken.contains(&file) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(project.template_dir().join(name)) else {
            continue;
        };
        let own: Vec<&Use> = uses.iter().filter(|u| &u.template == name).collect();

        // Properties: for an infoblock template, that infoblock's properties; for others, any.
        let mut iblocks: Vec<usize> = own.iter().filter_map(|u| u.iblock).collect();
        if iblocks.is_empty() {
            iblocks = (0..project.iblocks.len()).collect();
        }
        let codes: BTreeSet<&str> = iblocks
            .iter()
            .filter_map(|i| project.iblocks.get(*i))
            .flat_map(|ib| ib.properties.iter().map(|p| p.code.as_str()))
            .collect();
        if !project.iblocks.is_empty() {
            for (line, code) in prop_refs(&source) {
                if codes.contains(code.as_str()) {
                    continue;
                }
                let whose: Vec<&str> = iblocks
                    .iter()
                    .filter_map(|i| project.iblocks.get(*i))
                    .map(|ib| ib.code())
                    .collect();
                let hint = match nearest(&code, codes.iter().copied()) {
                    Some(close) => format!("perhaps you meant {close}"),
                    None => format!(
                        "infoblock properties ({}) are in schema/ and AGENTS.md",
                        whose.join(", ")
                    ),
                };
                diagnostics.push(
                    Diagnostic::error(
                        "BX504",
                        file.clone(),
                        format!(
                            "property {code} is not in the infoblock schema ({})",
                            whose.join(", ")
                        ),
                    )
                    .at_line(Some(line))
                    .with_hint(hint),
                );
            }
        }

        // Variables: everything the template did not declare itself must come in the data.
        let known: BTreeSet<&str> = if !own.is_empty() {
            own.iter()
                .flat_map(|u| u.keys.iter().map(String::as_str))
                .collect()
        } else if let Some(block) = bystrex_core::layout::component_of(name) {
            let Some(keys) = block_keys(block) else {
                continue;
            };
            keys.iter().copied().chain(["request", "site"]).collect()
        } else {
            all_keys.clone()
        };
        let Ok(template) = site.env.get_template(name) else {
            continue;
        };
        let mut unknown: Vec<String> = template
            .undeclared_variables(false)
            .into_iter()
            .filter(|v| {
                let v = v.as_str();
                !known.contains(v) && !globals.contains(&v) && !BUILTINS.contains(&v)
            })
            .collect();
        unknown.sort();
        for var in unknown {
            let available: Vec<&str> = known.iter().copied().collect();
            diagnostics.push(
                Diagnostic::warning(
                    "BX506",
                    file.clone(),
                    format!("variable {var} is not passed to this template"),
                )
                .at_line(first_line(&source, &var))
                .with_hint(format!("available: {}", available.join(", "))),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_property_references() {
        let source = "{{ element.props.BRAND }}\n{# item.props.OLD #}\n\
                      {% for k, v in element.props.items() %}{{ props[\"COLOR\"] }}{% endfor %}\n\
                      {{ myprops.X }}{{ e.props['SIZE'] }}";
        assert_eq!(
            prop_refs(source),
            vec![(1, "BRAND".into()), (3, "COLOR".into()), (4, "SIZE".into())]
        );
    }

    #[test]
    fn line_of_whole_word() {
        assert_eq!(first_line("{{ items }}\n{{ item }}", "item"), Some(2));
    }
}
