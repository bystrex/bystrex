//! The `audit` record: what the previous site had besides data:
//! modules, site templates, event handlers, own components, address
//! processing rules. The import
//! turns it into the `MIGRATION.md` checklist: what was migrated automatically, what
//! is migrated by hand and what replaces it in Bystrex.
//!
//! The record is untrusted input: strings are truncated, backticks and line
//! breaks are removed, the number of lines in each list is limited.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::events::EVENTS;

/// How many lines of each list go into the checklist.
pub(crate) const MAX_ITEMS: usize = 500;
const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct AuditRecord {
    #[serde(default)]
    pub modules: Vec<AuditModule>,
    #[serde(default)]
    pub templates: Vec<AuditTemplate>,
    #[serde(default)]
    pub events: Vec<AuditEvent>,
    #[serde(default)]
    pub components: Vec<AuditComponent>,
    /// Which template was shown where: the previous site's conditions.
    #[serde(default)]
    pub assignments: Vec<AuditAssignment>,
    /// `urlrewrite.php` rules in application order.
    #[serde(default)]
    pub rewrites: Vec<AuditRewrite>,
    /// `.<type>.menu_ext.php` files: menu items appended by code.
    #[serde(default)]
    pub menu_ext: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditModule {
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditTemplate {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// Template folder from the site root: `/local/templates/main`.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditAssignment {
    pub template: String,
    /// The PHP expression under which the template was shown; empty means always.
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub sort: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditEvent {
    pub module: String,
    pub event: String,
    /// The handler as in code: `Handlers::onUpdate`.
    #[serde(default)]
    pub handler: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditComponent {
    /// `acme:catalog.top`.
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct AuditRewrite {
    /// Regular expression with delimiters: `#^/news/#`.
    pub condition: String,
    /// Replacement string with `$1`… or empty.
    #[serde(default)]
    pub rule: String,
    /// The component that registered the rule: `bitrix:news`.
    #[serde(default)]
    pub component: String,
    /// Handler file from the site root.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub sort: Option<i64>,
}

impl AuditRecord {
    /// Several `audit` records in an export are merged into one.
    pub fn merge(&mut self, other: AuditRecord) {
        self.modules.extend(other.modules);
        self.templates.extend(other.templates);
        self.assignments.extend(other.assignments);
        self.events.extend(other.events);
        self.components.extend(other.components);
        self.rewrites.extend(other.rewrites);
        self.menu_ext.extend(other.menu_ext);
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
            && self.templates.is_empty()
            && self.assignments.is_empty()
            && self.events.is_empty()
            && self.components.is_empty()
            && self.rewrites.is_empty()
            && self.menu_ext.is_empty()
    }
}

/// What happened to a module of the previous site.
enum Fate {
    /// Present in the core, data migrated by the import.
    Done(&'static str),
    /// Present in Bystrex, but enabled or configured by hand.
    Manual(&'static str),
    /// Bystrex has no equivalent yet.
    Later(&'static str),
    /// Not needed on the new site.
    Unneeded(&'static str),
}

fn module_fate(id: &str) -> Option<Fate> {
    use Fate::*;
    Some(match id {
        "main" => Done("core"),
        "iblock" => Done("infoblocks: schema in `schema/*.auto.toml`, data in the database"),
        "search" => Done("search: the index is built on import"),
        "fileman" => Done("pages in `pages/`, menus in `menu/*.toml`"),
        "seo" => {
            Done("infoblock SEO templates and ready values are migrated; `sitemap.xml` is built automatically")
        }
        "socialservices" => Manual("social sign-in: app keys are set in the admin"),
        "form" => Done("web forms in `forms/*.toml`; results are not migrated"),
        "catalog" => Manual("the \"Catalog\" module: `[modules] catalog = true` in `bystrex.toml`"),
        "sale" | "currency" => Manual("the \"Shop\" module: `[modules] shop = true` in `bystrex.toml`"),
        "highloadblock" => Done("reference tables: schema in `schema/*.auto.toml`, records in the database"),
        "subscribe" | "sender" => Later("the \"Marketing\" module"),
        "blog" | "forum" | "vote" | "socialnetwork" | "idea" | "learning" => {
            Later("the \"Communities\" module")
        }
        "security" => Unneeded("protection is built into the core, see SECURITY.md"),
        "perfmon" | "compression" | "scale" | "cluster" => {
            Unneeded("performance is a property of the core")
        }
        "clouds" => Unneeded("files migrated to `data/upload/`"),
        "bitrixcloud" | "translate" | "ui" => Unneeded("a 1C-Bitrix service module"),
        _ => return None,
    })
}

/// An export string for Markdown: one line, no backticks, no longer than the limit.
fn text(s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() || c == '`' { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    match flat.char_indices().nth(MAX_TEXT) {
        Some((cut, _)) => format!("{}…", &flat[..cut]),
        None => flat.to_owned(),
    }
}

pub(crate) fn code(s: &str) -> String {
    format!("`{}`", text(s))
}

/// The Bystrex event for a public event of the previous site.
fn event_analog(event: &str) -> Option<&'static str> {
    EVENTS
        .iter()
        .find(|e| e.bitrix.iter().any(|b| b.eq_ignore_ascii_case(event)))
        .map(|e| e.name)
}

pub(crate) fn more(out: &mut String, total: usize) {
    if total > MAX_ITEMS {
        let _ = writeln!(out, "- … and {} more", total - MAX_ITEMS);
    }
}

/// A `MIGRATION.md` section: `- [x]` means migrated automatically, `- [ ]` means do by hand.
/// `assigned` is the outcome of migrating template conditions (`migrate_assign::apply`);
/// without migration, `migrate_assign::preview`.
pub fn checklist(audit: &AuditRecord, assigned: &[crate::migrate_assign::Assigned]) -> String {
    let mut out = String::from("## Old site audit\n");

    if !audit.modules.is_empty() {
        out.push_str("\n### Modules\n\n");
        for m in audit.modules.iter().take(MAX_ITEMS) {
            let version = m
                .version
                .as_deref()
                .map(|v| format!(" {}", text(v)))
                .unwrap_or_default();
            let name = format!("{}{version}", code(&m.id));
            let line = match module_fate(&m.id) {
                Some(Fate::Done(note)) => format!("- [x] {name} — {note}"),
                Some(Fate::Manual(note)) => format!("- [ ] {name} — {note}"),
                Some(Fate::Later(note)) => format!("- [ ] {name} — not yet: {note}"),
                Some(Fate::Unneeded(note)) => format!("- [x] {name} — not needed: {note}"),
                None if m.id.contains('.') => format!(
                    "- [ ] {name} — a third-party module: port the logic to a plugin in \
                     `local/php_interface/` or a module in `local/modules/`"
                ),
                None => {
                    format!("- [ ] {name} — Bystrex has no equivalent: decide whether you need it")
                }
            };
            out.push_str(&line);
            out.push('\n');
        }
        more(&mut out, audit.modules.len());
    }

    if !audit.templates.is_empty() {
        out.push_str(
            "\n### Site templates\n\nThe header and footer become the site template's `layout`; \
             component templates are converted by `bystrex migrate template <component template folder>`.\n\n",
        );
        for t in audit.templates.iter().take(MAX_ITEMS) {
            let name = t
                .name
                .as_deref()
                .map(|n| format!(" \"{}\"", text(n)))
                .unwrap_or_default();
            let path = t
                .path
                .as_deref()
                .map(|p| format!(" in {}", code(p)))
                .unwrap_or_default();
            let _ = writeln!(out, "- [ ] {}{name}{path}", code(&t.id));
        }
        more(&mut out, audit.templates.len());
    }
    crate::migrate_assign::section(&mut out, assigned);

    if !audit.events.is_empty() {
        out.push_str(
            "\n### Event handlers\n\nA plugin is `local/php_interface/init.js`: \
             `AddEventHandler(\"module\", \"Event\", fn)` with the same event names.\n\n",
        );
        for e in audit.events.iter().take(MAX_ITEMS) {
            let place = match (&e.file, e.line) {
                (Some(f), Some(l)) => format!(" ({}:{l})", text(f)),
                (Some(f), None) => format!(" ({})", text(f)),
                _ => String::new(),
            };
            let handler = if e.handler.trim().is_empty() {
                String::new()
            } else {
                format!(" → {}", code(&e.handler))
            };
            let analog = match event_analog(&e.event) {
                Some(name) => format!("port to a plugin, Bystrex event {}", code(name)),
                None => "Bystrex has no equivalent".to_owned(),
            };
            let _ = writeln!(
                out,
                "- [ ] {}:{}{handler}{place} — {analog}",
                code(&e.module),
                code(&e.event)
            );
        }
        more(&mut out, audit.events.len());
    }

    if !audit.components.is_empty() {
        out.push_str(
            "\n### Own components\n\nThe same folder `local/components/<namespace>/<name>/`: \
             logic in `component.js` with `bystrex.component`, the template via `bystrex migrate template`. \
             With a code export, the import makes the drafts itself.\n\n",
        );
        for c in audit.components.iter().take(MAX_ITEMS) {
            let path = c
                .path
                .as_deref()
                .map(|p| format!(" in {}", code(p)))
                .unwrap_or_default();
            let _ = writeln!(out, "- [ ] {}{path}", code(&c.name));
        }
        more(&mut out, audit.components.len());
    }

    if !audit.rewrites.is_empty() {
        rewrites(&mut out, &audit.rewrites);
    }

    if !audit.menu_ext.is_empty() {
        out.push_str(
            "\n### Menu extensions\n\nThese files added menu items with code that \
             was not recognized as a plain `bitrix:menu.sections` call. Only the items \
             from menu files were migrated: add the missing ones to `menu/`, infoblock sections — \
             with the line `sections = { iblock = \"code\", depth = 1 }` in the folder menu.\n\n",
        );
        for path in audit.menu_ext.iter().take(MAX_ITEMS) {
            let _ = writeln!(out, "- [ ] {}", code(path));
        }
        more(&mut out, audit.menu_ext.len());
    }
    out
}

/// `urlrewrite.php` rules: a SEF component rule is covered by infoblock masks,
/// a custom rule rewrites the address inside 1C-Bitrix, so its addresses must
/// be redirected or turned into a page.
fn rewrites(out: &mut String, rules: &[AuditRewrite]) {
    out.push_str(
        "\n### Address rules (`urlrewrite.php`)\n\nThe old addresses from `sitemap.xml` \
         are checked by `bystrex migrate verify`.\n\n",
    );
    for r in rules.iter().take(MAX_ITEMS) {
        let target = if r.rule.trim().is_empty() {
            r.path.clone()
        } else {
            format!("{}?{}", r.path, r.rule)
        };
        let name = format!("{} → {}", code(&r.condition), code(&target));
        let line = if !r.component.trim().is_empty() && r.rule.trim().is_empty() {
            format!(
                "- [x] {name} ({}) — the component addresses are built by the infoblock SEF masks",
                code(&r.component)
            )
        } else {
            format!(
                "- [ ] {name} — own rule: Bystrex does not parse such addresses; \
                 add `redirect` records to the new addresses or a page in `pages/`"
            )
        };
        out.push_str(&line);
        out.push('\n');
    }
    more(out, rules.len());
}

#[cfg(test)]
mod tests;
