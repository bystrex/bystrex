//! Checking `[[site]]` from `bystrex.toml`: the same as `bystrex check` reports.

use super::{default_index, SiteConfig};

/// Site ID: 1–16 lowercase Latin letters, digits and `_`.
pub fn is_id(id: &str) -> bool {
    (1..=16).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Site template name: a folder in `local/templates/`.
pub fn is_template_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Semantic errors of the site list.
pub fn problems(sites: &[SiteConfig]) -> Vec<String> {
    let mut out = Vec::new();
    if sites.is_empty() {
        out.push("site: at least one site is required".to_owned());
        return out;
    }
    let many = sites.len() > 1;
    let key = |s: &SiteConfig, field: &str| {
        if many {
            format!("site[{}].{field}", s.id)
        } else {
            format!("site.{field}")
        }
    };
    if sites.iter().filter(|s| s.is_default).count() > 1 {
        out.push("site: there can be only one default site (default = true)".to_owned());
    }
    if sites.get(default_index(sites)).is_some_and(|s| !s.active) {
        out.push("site: the default site must be active".to_owned());
    }
    for (n, site) in sites.iter().enumerate() {
        if !is_id(&site.id) {
            out.push(format!(
                "{} = \"{}\" — expected 1–16 lowercase Latin letters, digits and \"_\"",
                key(site, "id"),
                site.id
            ));
        }
        if sites[..n].iter().any(|s| s.id == site.id) {
            out.push(format!("site: ID \"{}\" is repeated", site.id));
        }
        let dir = &site.site_dir;
        let clean = dir
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
            && !dir.contains("//")
            && !dir.split('/').any(|part| part == "." || part == "..");
        if !dir.is_empty() && (!dir.starts_with('/') || dir.ends_with('/') || !clean) {
            out.push(format!(
                "{} = \"{dir}\" — expected an empty string or a path like /shop: Latin letters, digits, \"-\", \"_\"",
                key(site, "site_dir")
            ));
        }
        if let Some(tz) = &site.timezone {
            if crate::config::parse_offset(tz).is_none() {
                out.push(format!(
                    "{} = \"{tz}\" — expected an offset like +03:00 or UTC",
                    key(site, "timezone")
                ));
            }
        }
        if site.base_url.ends_with('/') {
            out.push(format!(
                "{} must not end with a slash",
                key(site, "base_url")
            ));
        }
        let templates = std::iter::once(site.template())
            .chain(site.template_rule.iter().map(|r| r.template.as_str()));
        for template in templates.filter(|t| !is_template_name(t)) {
            out.push(format!(
                "{} = \"{template}\" — expected a folder name in local/templates/: Latin letters, digits, \"_\", \"-\", \".\"",
                key(site, "template")
            ));
        }
        if site.week_start.is_some_and(|d| d > 6) {
            out.push(format!(
                "{} — from 0 (Sunday) to 6",
                key(site, "week_start")
            ));
        }
    }
    out
}
