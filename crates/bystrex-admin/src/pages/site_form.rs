//! Site form (`site_edit.php`): fields ↔ `[[site]]` in `bystrex.toml`.

use bystrex_core::sites::{Condition, SiteConfig, TemplateRule};

use super::langs::LANGUAGES;
use crate::params::Params;
use crate::view::{Choice, Field, Grid, Tab};

/// Empty rows in the template table for new conditions.
const NEW_RULES: usize = 2;

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const CONDITIONS: [Condition; 3] = [Condition::Always, Condition::Dir, Condition::Param];

fn condition_value(c: Condition) -> &'static str {
    match c {
        Condition::Always => "always",
        Condition::Dir => "dir",
        Condition::Param => "param",
    }
}

/// Site folder for people: `""` → `/`, `/en` → `/en/`.
pub(super) fn dir_label(site_dir: &str) -> String {
    format!("{site_dir}/")
}

/// Site folder from the form: `/`, `/en/`, `en` → `""`, `/en`, `/en`.
fn dir_from(text: &str) -> String {
    let t = text.trim().trim_end_matches('/');
    match t {
        "" => String::new(),
        t if t.starts_with('/') => t.to_owned(),
        t => format!("/{t}"),
    }
}

fn opt(form: &Params, key: &str) -> Option<String> {
    Some(form.text(key).trim().to_owned()).filter(|v| !v.is_empty())
}

/// List options with the current value, even if it is not among the known ones.
fn with_current(mut options: Vec<Choice>, current: &str) -> Vec<Choice> {
    if !current.is_empty() && !options.iter().any(|o| o.value == current) {
        options.push(Choice::new(current, current));
    }
    options
}

fn template_choices(templates: &[String], current: &str) -> Vec<Choice> {
    let options = templates.iter().map(|t| Choice::new(t, t)).collect();
    with_current(options, current)
}

/// The site from the form: all `[[site]]` fields are in the form.
pub(super) fn from_form(form: &Params, id: String) -> SiteConfig {
    let count = form
        .int("R_COUNT")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(100);
    let template_rule = (0..count)
        .filter(|n| !form.flag(&format!("R{n}_DEL")))
        .filter_map(|n| {
            let key = |c: &str| format!("R{n}_{c}");
            let template = form.text(&key("TEMPLATE")).trim().to_owned();
            let condition = match form.text(&key("TYPE")).as_str() {
                "dir" => Condition::Dir,
                "param" => Condition::Param,
                _ => Condition::Always,
            };
            (!template.is_empty()).then(|| TemplateRule {
                template,
                sort: form.int(&key("SORT")).unwrap_or(100),
                condition,
                value: form.text(&key("VALUE")).trim().to_owned(),
            })
        })
        .collect();
    SiteConfig {
        id,
        active: form.flag("ACTIVE"),
        is_default: form.flag("DEF"),
        name: form.text("NAME").trim().to_owned(),
        base_url: form
            .text("SERVER_URL")
            .trim()
            .trim_end_matches('/')
            .to_owned(),
        site_dir: dir_from(&form.text("DIR")),
        domains: form
            .text("DOMAINS")
            .lines()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_owned)
            .collect(),
        sort: form.int("SORT").unwrap_or(100),
        email: opt(form, "EMAIL"),
        lang: opt(form, "LANGUAGE_ID").unwrap_or_else(|| "ru".into()),
        timezone: opt(form, "TIMEZONE"),
        template: opt(form, "TEMPLATE").filter(|t| t != bystrex_core::sites::DEFAULT_TEMPLATE),
        template_rule,
        date_format: opt(form, "FORMAT_DATE").filter(|f| f != "DD.MM.YYYY"),
        datetime_format: opt(form, "FORMAT_DATETIME").filter(|f| f != "DD.MM.YYYY HH:MI:SS"),
        week_start: form
            .int("WEEK_START")
            .and_then(|d| u8::try_from(d).ok())
            .filter(|d| *d != 1),
        rtl: form.text("DIRECTION") == "rtl",
    }
}

/// Form tabs: "Site" and "Templates".
pub(super) fn tabs(s: &SiteConfig, existing: bool, templates: &[String]) -> (Vec<Tab>, usize) {
    let mut main = vec![if existing {
        Field::readonly("ID", &s.id)
    } else {
        Field::new("text", "LID", "ID")
            .value(&s.id)
            .required(true)
            .hint("lowercase ASCII letters and digits, for example s2; cannot be changed later")
    }];
    let languages = LANGUAGES
        .iter()
        .map(|(code, name)| Choice::new(*code, format!("[{code}] {name}")))
        .collect();
    main.extend([
        Field::new("checkbox", "ACTIVE", "Active").checked(s.active),
        Field::new("text", "NAME", "Name")
            .value(&s.name)
            .required(true),
        Field::new("checkbox", "DEF", "Default")
            .checked(s.is_default)
            .hint("requests that match no other site go to this site"),
        Field::new("textarea", "DOMAINS", "Domain name")
            .value(s.domains.join("\n"))
            .hint("one per line, *.example.com allowed; empty means any domain"),
        Field::new("text", "DIR", "Site folder")
            .value(dir_label(&s.site_dir))
            .hint("/ or /en/ — the site is chosen by domain and folder; this is also #SITE_DIR#"),
        Field::new("number", "SORT", "Sort")
            .value(s.sort.to_string())
            .hint("check order when choosing a site"),
        Field::heading("Parameters"),
        Field::new("text", "SERVER_URL", "Server URL")
            .value(&s.base_url)
            .hint("the site address for mail and canonical links: https://example.com"),
        Field::new("text", "EMAIL", "Default e-mail").value(s.email.clone().unwrap_or_default()),
        Field::new("select", "LANGUAGE_ID", "Language")
            .options(with_current(languages, &s.lang))
            .value(&s.lang),
        Field::new("text", "TIMEZONE", "Time zone")
            .value(s.timezone.clone().unwrap_or_default())
            .hint("+03:00, -05:30 or UTC; dates in the database are in the default site's time"),
        Field::heading("Regional settings"),
        Field::new("text", "FORMAT_DATE", "Date format").value(s.date_format()),
        Field::new("text", "FORMAT_DATETIME", "Date and time format").value(s.datetime_format()),
        Field::new("select", "WEEK_START", "First day of the week")
            .options(
                DAYS.iter()
                    .enumerate()
                    .map(|(n, d)| Choice::new(n.to_string(), *d))
                    .collect(),
            )
            .value(s.week_start().to_string()),
        Field::readonly("Encoding", "UTF-8"),
        Field::new("select", "DIRECTION", "Text direction")
            .options(vec![
                Choice::new("ltr", "Left to right"),
                Choice::new("rtl", "Right to left"),
            ])
            .value(if s.rtl { "rtl" } else { "ltr" }),
    ]);

    let kinds: Vec<Choice> = CONDITIONS
        .iter()
        .map(|c| Choice::new(condition_value(*c), c.label()))
        .collect();
    let total = s.template_rule.len() + NEW_RULES;
    let rows = (0..total)
        .map(|n| {
            let r = s.template_rule.get(n);
            let key = |c: &str| format!("R{n}_{c}");
            let current = r.map(|r| r.template.as_str()).unwrap_or_default();
            vec![
                Field::new("select", key("TEMPLATE"), "")
                    .options(template_choices(templates, current))
                    .empty("—")
                    .value(current),
                Field::new("number", key("SORT"), "")
                    .value(r.map_or_else(|| "100".to_owned(), |r| r.sort.to_string())),
                Field::new("select", key("TYPE"), "")
                    .options(kinds.clone())
                    .value(condition_value(r.map(|r| r.condition).unwrap_or_default())),
                Field::new("text", key("VALUE"), "")
                    .value(r.map(|r| r.value.clone()).unwrap_or_default()),
                if r.is_some() {
                    Field::new("checkbox", key("DEL"), "")
                } else {
                    Field::readonly("", "")
                },
            ]
        })
        .collect();
    let template_tab = vec![
        Field::new("select", "TEMPLATE", "Site template")
            .options(template_choices(templates, s.template()))
            .value(s.template())
            .hint("folder local/templates/<name>/; shared component templates are in local/templates/.default/"),
        Field::grid(
            "Conditional templates",
            Grid {
                columns: ["Template", "Sort", "Condition type", "Condition", "Del."]
                    .iter()
                    .map(|c| (*c).to_owned())
                    .collect(),
                rows,
            },
        )
        .hint("Checked in sort order; the first match applies. For a folder: /promo/; a URL parameter: print=Y."),
    ];
    (
        vec![
            Tab::new("edit1", "Site", main),
            Tab::new("edit2", "Templates", template_tab),
        ],
        total,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs() {
        assert_eq!(dir_from("/"), "");
        assert_eq!(dir_from(" /en/ "), "/en");
        assert_eq!(dir_from("en"), "/en");
        assert_eq!(dir_label(""), "/");
        assert_eq!(dir_label("/en"), "/en/");
    }
}
