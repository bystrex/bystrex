//! Site migration: `site` records, sites of the previous system (`CSite`) with
//! regional settings, become `[[site]]` in `bystrex.toml`.
//! A site with the same ID is updated: name, folder, domains, sort, email
//! address, language, date formats, first day of the week, text direction. The address
//! (`base_url`), time zone and templates set on the new site stay.
//! The previous system's default site takes the place of the default site
//! created by `bystrex init`, unless another record refers to it.
//!
//! Records are untrusted: the resulting list passes the same checks as
//! `bystrex check`; if they fail, the file is not changed.

use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;

use crate::migrate_audit::{code, more, MAX_ITEMS};
use crate::sites::{self, file, SiteConfig};

const MAX_TEXT: usize = 255;
const MAX_DOMAINS: usize = 50;

fn yes() -> bool {
    true
}

fn default_sort() -> i64 {
    100
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteRecord {
    /// Site ID (`LID`): `s1`.
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default, rename = "default")]
    pub is_default: bool,
    /// Site folder: `/` or `/en/`.
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default = "default_sort")]
    pub sort: i64,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub date_format: Option<String>,
    #[serde(default)]
    pub datetime_format: Option<String>,
    #[serde(default)]
    pub week_start: Option<u8>,
    #[serde(default)]
    pub rtl: bool,
}

/// Site migration outcome.
#[derive(Debug, Default)]
pub struct Written {
    /// Number of sites written; 0 means the file did not change.
    pub sites: usize,
    pub notes: Vec<String>,
    pub errors: Vec<String>,
}

/// Bitrix folder (`/`, `/en/`) → `site_dir` (`""`, `/en`).
fn site_dir(dir: &str) -> String {
    match dir.trim().trim_end_matches('/') {
        "" => String::new(),
        t if t.starts_with('/') => t.to_owned(),
        t => format!("/{t}"),
    }
}

fn text(value: Option<&String>) -> Option<String> {
    value
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty() && v.len() <= MAX_TEXT && !v.chars().any(char::is_control))
}

/// A domain without scheme and path: Latin letters, digits, `-`, `.`, `*.` at the start.
fn domain(value: &str) -> Option<String> {
    let d = value.trim().to_ascii_lowercase();
    let body = d.strip_prefix("*.").unwrap_or(&d);
    let ok = !body.is_empty()
        && d.len() <= MAX_TEXT
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    ok.then_some(d)
}

fn apply(site: &mut SiteConfig, r: &SiteRecord) {
    site.id = r.id.trim().to_owned();
    site.name = r.name.split_whitespace().collect::<Vec<_>>().join(" ");
    site.active = r.active;
    site.site_dir = site_dir(&r.dir);
    site.domains = r.domains.iter().filter_map(|d| domain(d)).collect();
    site.sort = r.sort;
    site.email = text(r.email.as_ref()).or(site.email.take());
    if let Some(lang) = text(r.lang.as_ref()) {
        site.lang = lang;
    }
    site.date_format = text(r.date_format.as_ref()).or(site.date_format.take());
    site.datetime_format = text(r.datetime_format.as_ref()).or(site.datetime_format.take());
    site.week_start = r.week_start.filter(|d| *d <= 6).or(site.week_start);
    site.rtl = r.rtl;
}

/// Merges the sites of `bystrex.toml` with the records and writes the file.
pub fn write(root: &Path, records: Vec<SiteRecord>) -> Written {
    let mut out = Written::default();
    if records.is_empty() {
        return out;
    }
    if records.len() > MAX_ITEMS || records.iter().any(|r| r.domains.len() > MAX_DOMAINS) {
        out.errors.push("sites: the list is too long".into());
        return out;
    }
    let path = root.join("bystrex.toml");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let mut list = match crate::config::Config::parse(&current) {
        Ok(config) => config.sites,
        Err(e) => {
            out.errors
                .push(format!("sites: bystrex.toml not parsed: {e}"));
            return out;
        }
    };
    let ids: Vec<&str> = records.iter().map(|r| r.id.trim()).collect();
    for r in &records {
        let id = r.id.trim();
        let at = list.iter().position(|s| s.id == id).or_else(|| {
            // The default site from `bystrex init` becomes the previous main site.
            let d = sites::default_index(&list);
            (r.is_default && list.get(d).is_some_and(|s| !ids.contains(&s.id.as_str())))
                .then_some(d)
        });
        let index = match at {
            Some(i) => {
                if list[i].id != id {
                    out.notes.push(format!(
                        "- [x] the default site {} is now named {}, as on the old site",
                        code(&list[i].id),
                        code(id)
                    ));
                }
                i
            }
            None => {
                let base = list.get(sites::default_index(&list));
                let mut site = SiteConfig {
                    base_url: base.map(|s| s.base_url.clone()).unwrap_or_default(),
                    ..SiteConfig::default()
                };
                if let Some(d) = r
                    .domains
                    .iter()
                    .find_map(|d| domain(d))
                    .filter(|d| !d.starts_with("*."))
                {
                    let scheme = site.base_url.split_once("://").map_or("https", |(s, _)| s);
                    site.base_url = format!("{scheme}://{d}");
                }
                out.notes.push(format!(
                    "- [ ] site {}: check address {} and the template in bystrex.toml",
                    code(id),
                    code(&site.base_url)
                ));
                list.push(site);
                list.len() - 1
            }
        };
        apply(&mut list[index], r);
        if r.is_default {
            for (n, s) in list.iter_mut().enumerate() {
                s.is_default = n == index;
            }
        }
    }
    let problems = sites::problems(&list);
    if !problems.is_empty() {
        out.notes.clear();
        out.errors
            .push(format!("sites not moved: {}", problems.join("; ")));
        return out;
    }
    let saved = file::replace(&current, &list)
        .map_err(|e| e.to_string())
        .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()));
    match saved {
        Ok(()) => out.sites = records.len(),
        Err(e) => {
            out.notes.clear();
            out.errors
                .push(format!("sites: bystrex.toml not written: {e}"));
        }
    }
    out
}

/// The `MIGRATION.md` section about sites.
pub fn checklist(written: &Written) -> Option<String> {
    if written.notes.is_empty() {
        return None;
    }
    let mut out = String::from("## Sites\n\n");
    for note in written.notes.iter().take(MAX_ITEMS) {
        let _ = writeln!(out, "{note}");
    }
    more(&mut out, written.notes.len());
    Some(out)
}

#[cfg(test)]
mod tests;
