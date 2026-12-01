//! Display conditions of the previous site's templates →
//! `[[site.template_rule]]` of the main site in `bystrex.toml`.
//!
//! Only two kinds of conditions from the Bitrix site form are migrated, written
//! whole and without additions: "for a folder or file" `CSite::InDir('/promo/')` and
//! "URL parameter" `$_GET['print']=='Y'`. Any other PHP expression is neither
//! executed nor guessed; it stays an item for a human.

use std::path::Path;

use crate::config::Config;
use crate::layout;
use crate::migrate_audit::{code, more, AuditAssignment, MAX_ITEMS};
use crate::sites::{self, check::is_template_name, Condition, TemplateRule};

/// Sort of an assignment without a `sort` field, like a `[[site.template_rule]]` rule.
const DEFAULT_SORT: i64 = 100;
/// Length limit of a condition value: a folder address or a parameter.
const MAX_VALUE: usize = 255;

/// What was done with one assignment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The rule was appended to `bystrex.toml`.
    Added,
    /// Such a rule already exists.
    Present,
    /// The template without a condition matches the site's main template.
    Main,
    /// The template without a condition became the main one: `template = "…"`.
    MainSet,
    /// The template without a condition differs from the main one set in `bystrex.toml`.
    MainDiffers(String),
    /// The condition is understood, but the template `local/templates/<template>/layout.html` was not migrated.
    NoTemplate,
    /// A template without a condition comes earlier by sort: the assignment never fired.
    Unreachable,
    /// The condition is not migrated automatically.
    Manual,
}

/// An assignment and the migration outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assigned {
    pub template: String,
    /// The source PHP condition; empty means no condition.
    pub condition: String,
    /// The Bystrex rule for an understood condition.
    pub rule: Option<TemplateRule>,
    pub status: Status,
}

/// A Bitrix site form condition → kind and value of a Bystrex rule.
pub fn parse(condition: &str) -> Option<(Condition, String)> {
    let c = condition.trim().trim_end_matches(';').trim_end();
    if let Some(rest) = strip_prefix_ci(c, "CSite::InDir(") {
        let (value, tail) = quoted(rest.trim_start())?;
        return (tail.trim() == ")" && dir_value(value))
            .then(|| (Condition::Dir, value.to_owned()));
    }
    if let Some(rest) = strip_prefix_ci(c, "isset(") {
        let (name, tail) = get_param(rest.trim_start())?;
        return (tail.trim() == ")").then(|| (Condition::Param, name.to_owned()));
    }
    let (name, tail) = get_param(c)?;
    let rest = tail.trim_start().strip_prefix("==")?.trim_start();
    let (value, tail) = quoted(rest)?;
    (tail.trim().is_empty() && param_value(value))
        .then(|| (Condition::Param, format!("{name}={value}")))
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// A string in single or double quotes without escaping inside.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let body = &text[1..];
    let end = body.find(quote)?;
    let value = &body[..end];
    (!value.contains('\\')).then(|| (value, &body[end + 1..]))
}

/// `$_GET['name']` at the start of the text → parameter name and the remainder.
fn get_param(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("$_GET[")?.trim_start();
    let (name, tail) = quoted(rest)?;
    let tail = tail.trim_start().strip_prefix(']')?;
    let ok = !name.is_empty()
        && name.len() <= MAX_VALUE
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    ok.then_some((name, tail))
}

fn dir_value(value: &str) -> bool {
    value.starts_with('/') && plain(value) && !value.chars().any(char::is_whitespace)
}

fn param_value(value: &str) -> bool {
    plain(value)
}

/// A short string without control characters, quotes and `$`: PHP interpolation
/// is not migrated, and the value fits safely into TOML and Markdown.
fn plain(value: &str) -> bool {
    value.len() <= MAX_VALUE
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '$' | '\'' | '"' | '`' | '\\'))
}

/// Assignments by sort with their outcome; `has_template` says whether the template folder exists.
/// Changes the main site `site` if something is migrated.
pub fn plan(
    site: &mut sites::SiteConfig,
    list: &[AuditAssignment],
    has_template: impl Fn(&str) -> bool,
) -> Vec<Assigned> {
    let mut sorted: Vec<&AuditAssignment> = list.iter().collect();
    sorted.sort_by_key(|a| a.sort.unwrap_or(DEFAULT_SORT));
    let mut out = Vec::with_capacity(sorted.len());
    let mut fallback = false;
    for a in sorted {
        let template = a.template.trim().to_owned();
        let condition = a.condition.trim().to_owned();
        let valid = is_template_name(&template);
        let mut item = Assigned {
            template: template.clone(),
            condition: condition.clone(),
            rule: None,
            status: Status::Manual,
        };
        if fallback {
            item.status = Status::Unreachable;
        } else if condition.is_empty() {
            fallback = true;
            item.status = main(site, &template, valid && has_template(&template));
        } else if let Some((kind, value)) = parse(&condition) {
            let rule = TemplateRule {
                template: template.clone(),
                sort: a.sort.unwrap_or(DEFAULT_SORT),
                condition: kind,
                value,
            };
            item.status = if !valid {
                Status::Manual
            } else if site.template_rule.iter().any(|r| same(r, &rule)) {
                Status::Present
            } else if !has_template(&template) {
                Status::NoTemplate
            } else {
                site.template_rule.push(rule.clone());
                Status::Added
            };
            item.rule = valid.then_some(rule);
        }
        out.push(item);
    }
    out
}

fn same(a: &TemplateRule, b: &TemplateRule) -> bool {
    a.template == b.template && a.condition == b.condition && a.value == b.value
}

/// The template without a condition is the previous site's main template.
fn main(site: &mut sites::SiteConfig, template: &str, exists: bool) -> Status {
    if site.template() == template {
        return Status::Main;
    }
    match &site.template {
        Some(own) => Status::MainDiffers(own.clone()),
        None if exists => {
            site.template = Some(template.to_owned());
            Status::MainSet
        }
        None => Status::NoTemplate,
    }
}

/// Outcome without migration: everything understood becomes an item with a ready rule.
pub fn preview(list: &[AuditAssignment]) -> Vec<Assigned> {
    plan(&mut sites::SiteConfig::default(), list, |_| false)
}

/// Migrates assignments into the main site of project `root`'s `bystrex.toml`.
/// The file is rewritten only if a rule was added and the file parsed.
pub fn apply(root: &Path, list: &[AuditAssignment]) -> std::io::Result<Vec<Assigned>> {
    let path = root.join("bystrex.toml");
    let text = std::fs::read_to_string(&path)?;
    // A template is migrated if its folder has `layout.html`: a folder with only
    // component templates will not lay out a page.
    let has_template = |t: &str| {
        root.join(layout::TEMPLATES)
            .join(t)
            .join("layout.html")
            .is_file()
    };
    let Ok(mut config) = Config::parse(&text) else {
        // A broken file is not rewritten: everything becomes items for a human.
        return Ok(preview(list));
    };
    let index = sites::default_index(&config.sites);
    let Some(site) = config.sites.get_mut(index) else {
        return Ok(Vec::new());
    };
    let result = plan(site, list, has_template);
    if result
        .iter()
        .any(|a| matches!(a.status, Status::Added | Status::MainSet))
    {
        let text = sites::file::replace(&text, &config.sites)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        crate::files::write_atomic(&path, &text)?;
    }
    Ok(result)
}

/// The rule as a TOML line for a checklist item. Values are checked by `parse`.
fn snippet(rule: &TemplateRule) -> String {
    let kind = match rule.condition {
        Condition::Always => "always",
        Condition::Dir => "dir",
        Condition::Param => "param",
    };
    let sort = if rule.sort == DEFAULT_SORT {
        String::new()
    } else {
        format!(", sort = {}", rule.sort)
    };
    format!(
        "{{ template = \"{}\", condition = \"{kind}\", value = \"{}\"{sort} }}",
        rule.template, rule.value
    )
}

/// Items of the "Template display conditions" section in `MIGRATION.md`.
pub fn section(out: &mut String, list: &[Assigned]) {
    let shown: Vec<&Assigned> = list.iter().filter(|a| a.status != Status::Main).collect();
    if shown.is_empty() {
        return;
    }
    out.push_str(
        "\n#### Template conditions\n\nA template by condition is `[[site.template_rule]]` \
         in `bystrex.toml` (condition `dir` — the address starts with a folder, `param` — a URL \
         parameter); a template for one page is `layout` in its front matter.\n\n",
    );
    for a in shown.iter().take(MAX_ITEMS) {
        let name = code(&a.template);
        let when = if a.condition.is_empty() {
            "without a condition".to_owned()
        } else {
            format!("with condition {}", code(&a.condition))
        };
        let rule = a
            .rule
            .as_ref()
            .map(|r| code(&snippet(r)))
            .unwrap_or_default();
        let dir = code(&format!("{}/{}/", layout::TEMPLATES, a.template));
        let line = match &a.status {
            Status::Added => format!("- [x] {name} {when} → rule {rule}"),
            Status::Present => format!("- [x] {name} {when} — the rule already exists"),
            Status::Main => continue,
            Status::MainSet => format!("- [x] {name} {when} — the main site template: `template` in `[site]`"),
            Status::MainDiffers(own) => format!(
                "- [ ] {name} {when} was the main template, `bystrex.toml` has {}: choose one",
                code(own)
            ),
            Status::NoTemplate if a.rule.is_some() => format!(
                "- [ ] {name} {when} — move the template to {dir} and add the rule {rule}"
            ),
            Status::NoTemplate => format!(
                "- [ ] {name} {when} — the old site's main template: move it to {dir} \
                 and set `template` in `[site]`"
            ),
            Status::Unreachable => format!(
                "- [x] {name} {when} — not shown: a template without a condition comes earlier in sort order"
            ),
            Status::Manual => format!(
                "- [ ] {name} {when} — the condition is not migrated automatically: add a \
                 `[[site.template_rule]]` rule or `layout` on the pages where it holds"
            ),
        };
        out.push_str(&line);
        out.push('\n');
    }
    more(out, shown.len());
}

#[cfg(test)]
mod tests;
