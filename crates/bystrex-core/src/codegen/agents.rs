//! The `AGENTS.md` block written by the core: the site's infoblocks, reference tables and events.
//! The rest of the file belongs to the site owner and is not changed.

use std::fmt::Write;

use crate::events::EVENTS;
use crate::schema::IblockSchema;
use crate::Project;

use super::dts::enabled;

pub(crate) const START: &str =
    "<!-- bystrex:auto — the core writes the block below when the schema changes; edits in it will be lost -->";
pub(crate) const END: &str = "<!-- /bystrex:auto -->";

const NEW_FILE: &str = "# AGENTS.md — for an AI agent working on this site\n\n\
The site runs on Bystrex, compatible with 1C-Bitrix. Check with `bystrex check`, \
the dev server is `bystrex dev`. Read the matching skill in \
`.agents/skills/` first: it describes the installed version.\n";

/// The generated block together with its markers.
pub(crate) fn block(project: &Project) -> String {
    let mut out = format!("{START}\n\n## Site infoblocks\n");
    if project.iblocks.is_empty() {
        out.push_str(
            "\nNo infoblocks yet: the schema appears after `bystrex import` or in `schema/`.\n",
        );
    }
    let template = project.template_rel();
    for iblock in &project.iblocks {
        iblock_section(&mut out, iblock, &template);
    }
    if !project.references.is_empty() {
        out.push_str("\n## Reference tables\n\n");
        for r in &project.references {
            let _ = writeln!(out, "- `{}` — {}", r.code, r.name);
        }
    }
    out.push_str(
        "\n## Plugin events\n\n\
         Site code is `local/php_interface/*.js` with `// @ts-check` (instead of `init.php`); \
         types are in `local/php_interface/bystrex.d.ts`. Subscribe with `bystrex.on(event, fn)` \
         or the Bitrix way, `AddEventHandler(module, Bitrix event, fn)`. \
         `before:*` and `calc:*` run before the action and can cancel it, \
         `after:*` run after the response, through the queue, at least once. \
         Elements: `bystrex.iblock.list/count/page/get/add/update/delete` or \
         `CIBlockElement.GetList/GetByID/Add/Update/Delete` with the arguments, filter, \
         row shape and error texts of Bitrix `CIBlockElement`. Third-party modules \
         live in `local/modules/<vendor>.<module>/`.\n\n\
         | Bystrex | Bitrix |\n|---|---|\n",
    );
    for def in EVENTS.iter().filter(|d| enabled(project, d)) {
        let bitrix = if def.bitrix.is_empty() {
            "—".to_owned()
        } else {
            def.bitrix.join(", ")
        };
        let _ = writeln!(out, "| `{}` | {bitrix} |", def.name);
    }
    out.push_str(
        "\n## MCP\n\n`bystrex mcp` is a stdio server for the agent: `get_schema`, `check`, \
         `render_page`, `list_events`. The tools only read; make changes by editing files.\n",
    );
    let _ = write!(out, "\n{END}\n");
    out
}

fn iblock_section(out: &mut String, iblock: &IblockSchema, template: &str) {
    let h = &iblock.header;
    let _ = write!(out, "\n### {} — `{}`\n\n", h.name, iblock.code());
    for (label, mask) in [
        ("list", &h.url_list),
        ("section", &h.url_section),
        ("element", &h.url_element),
    ] {
        if let Some(mask) = mask {
            let _ = writeln!(out, "- Address ({label}): `{mask}`");
        }
    }
    let _ = writeln!(
        out,
        "- Templates: `{template}/{}`, `{template}/{}`; schema: `{}`",
        iblock.template_list(),
        iblock.template_element(),
        iblock.file
    );
    if iblock.properties.is_empty() {
        return;
    }
    out.push_str("\n| Property | Name | Type | Flags |\n|---|---|---|---|\n");
    for p in &iblock.properties {
        let kind = serde_json::to_value(p.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let kind = match &p.reference {
            Some(r) => format!("{kind} → `{r}`"),
            None => kind,
        };
        let flags: Vec<&str> = [
            (p.multiple, "multiple"),
            (p.required, "required"),
            (p.filterable, "in filter"),
            (p.sortable, "sorting"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
        let _ = writeln!(
            out,
            "| `{}` | {} | {kind} | {} |",
            p.code,
            p.name.replace('|', "\\|"),
            flags.join(", ")
        );
    }
}

/// New file text: the block is replaced in place or appended at the end.
pub(crate) fn merge(existing: Option<&str>, block: &str) -> String {
    let Some(text) = existing else {
        return format!("{NEW_FILE}\n{block}");
    };
    if let (Some(start), Some(end)) = (text.find(START), text.find(END)) {
        if start < end {
            let after = text[end + END.len()..].trim_start_matches('\n');
            return format!("{}{block}{after}", &text[..start]);
        }
    }
    let sep = if text.ends_with('\n') { "\n" } else { "\n\n" };
    format!("{text}{sep}{block}")
}
