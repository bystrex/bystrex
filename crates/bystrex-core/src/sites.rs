//! Sites: `[site]` or several `[[site]]` in `bystrex.toml`, like "Product
//! settings → Sites" in Bitrix. The request's site is chosen by domain and folder,
//! the site template by `[[site.template_rule]]` conditions.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::schema::IblockHeader;

/// Default site template.
pub const DEFAULT_TEMPLATE: &str = "main";
/// Default time zone.
pub const DEFAULT_TIMEZONE: &str = "+03:00";
/// Default site ID, as in Bitrix.
pub const DEFAULT_ID: &str = "s1";

fn default_id() -> String {
    DEFAULT_ID.to_owned()
}
fn default_name() -> String {
    "Bystrex".to_owned()
}
fn default_base_url() -> String {
    "http://localhost:8080".to_owned()
}
fn default_lang() -> String {
    "ru".to_owned()
}
fn default_sort() -> i64 {
    100
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_sort_default(v: &i64) -> bool {
    *v == default_sort()
}

/// Site template selection condition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    /// No condition.
    #[default]
    Always,
    /// For a folder or file: the address starts with `value`.
    Dir,
    /// URL parameter: `value` is `name=value` or `name`.
    Param,
}

impl Condition {
    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "without a condition",
            Self::Dir => "for a folder or file",
            Self::Param => "URL parameter",
        }
    }
}

/// A row of the site templates table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateRule {
    pub template: String,
    #[serde(default = "default_sort", skip_serializing_if = "is_sort_default")]
    pub sort: i64,
    #[serde(default)]
    pub condition: Condition,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

impl TemplateRule {
    fn matches(&self, path: &str, params: &[(String, String)]) -> bool {
        match self.condition {
            Condition::Always => true,
            Condition::Dir => !self.value.is_empty() && path.starts_with(&self.value),
            Condition::Param => match self.value.split_once('=') {
                Some((name, value)) => params.iter().any(|(k, v)| k == name && v == value),
                None => params.iter().any(|(k, _)| k == &self.value),
            },
        }
    }
}

/// One site: `[site]` or an element of `[[site]]`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// Site ID (`SITE_ID`, `LID`): `s1`, `s2`, ...
    #[serde(default = "default_id")]
    pub id: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub active: bool,
    /// The default site: requests that match no site go to it.
    #[serde(default, rename = "default", skip_serializing_if = "is_false")]
    pub is_default: bool,
    #[serde(default = "default_name")]
    pub name: String,
    /// Absolute site address without a trailing slash.
    #[serde(default = "default_base_url")]
    pub base_url: String,
    /// Site folder and the `#SITE_DIR#` value in SEF masks. An empty string is the root.
    #[serde(default)]
    pub site_dir: String,
    /// Domain names; empty means any domain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<String>,
    /// Check order when choosing a site.
    #[serde(default = "default_sort", skip_serializing_if = "is_sort_default")]
    pub sort: i64,
    /// Default e-mail: the sender address of the site's emails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default = "default_lang")]
    pub lang: String,
    /// Time zone of site dates (activity start and end): `+03:00`, `-05:30`, `UTC`.
    /// Moscow time by default, as on most Bitrix sites.
    /// Dates in the database are stored in the default site's time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// Site template: the `local/templates/<name>/` folder; `main` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Templates by condition; checked by sort, the first match applies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub template_rule: Vec<TemplateRule>,
    /// Regional settings: date format (`DD.MM.YYYY`), date and time format,
    /// first day of the week (0 is Sunday, 1 is Monday), text direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub datetime_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub week_start: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub rtl: bool,
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            id: default_id(),
            active: true,
            is_default: false,
            name: default_name(),
            base_url: default_base_url(),
            site_dir: String::new(),
            domains: Vec::new(),
            sort: default_sort(),
            email: None,
            lang: default_lang(),
            timezone: None,
            template: None,
            template_rule: Vec::new(),
            date_format: None,
            datetime_format: None,
            week_start: None,
            rtl: false,
        }
    }
}

impl SiteConfig {
    /// Name of the site's main template.
    pub fn template(&self) -> &str {
        self.template.as_deref().unwrap_or(DEFAULT_TEMPLATE)
    }

    /// Template for the request: the first matching condition by sort, otherwise the main one.
    pub fn template_for(&self, path: &str, params: &[(String, String)]) -> &str {
        let mut rules: Vec<&TemplateRule> = self.template_rule.iter().collect();
        rules.sort_by_key(|r| r.sort);
        rules
            .into_iter()
            .find(|r| r.matches(path, params))
            .map_or_else(|| self.template(), |r| r.template.as_str())
    }

    /// Site time zone offset from UTC in seconds; an invalid entry means UTC.
    pub fn utc_offset(&self) -> i32 {
        crate::config::parse_offset(self.timezone.as_deref().unwrap_or(DEFAULT_TIMEZONE))
            .unwrap_or(0)
    }

    pub fn date_format(&self) -> &str {
        self.date_format.as_deref().unwrap_or("DD.MM.YYYY")
    }

    pub fn datetime_format(&self) -> &str {
        self.datetime_format
            .as_deref()
            .unwrap_or("DD.MM.YYYY HH:MI:SS")
    }

    pub fn week_start(&self) -> u8 {
        self.week_start.unwrap_or(1)
    }

    /// The address falls into the site folder.
    fn holds(&self, path: &str) -> bool {
        let dir = self.site_dir.as_str();
        dir.is_empty()
            || path == dir
            || path
                .strip_prefix(dir)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    /// The domain matches the site: an exact match or `*.example.com`; without domains, any.
    fn serves(&self, host: Option<&str>) -> bool {
        if self.domains.is_empty() {
            return true;
        }
        let Some(host) = host.map(strip_migrate) else {
            return false;
        };
        self.domains.iter().any(|d| {
            let d = strip_migrate(d.trim()).to_ascii_lowercase();
            match d.strip_prefix("*.") {
                Some(base) => host
                    .strip_suffix(base)
                    .is_some_and(|sub| sub.ends_with('.')),
                None => host == d,
            }
        })
    }
}

fn strip_migrate(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) && !name.contains(':') => {
            name
        }
        _ => host,
    }
}

/// Index of the default site: the one marked `default`, otherwise the first.
pub fn default_index(sites: &[SiteConfig]) -> usize {
    sites.iter().position(|s| s.is_default).unwrap_or(0)
}

/// The request's site: active, matching by domain and folder; of several, the one with the
/// longer folder, then with an explicit domain, then by sort. Otherwise the default.
pub fn resolve(sites: &[SiteConfig], host: Option<&str>, path: &str) -> usize {
    let host = host.map(|h| h.trim().to_ascii_lowercase());
    sites
        .iter()
        .enumerate()
        .filter(|(_, s)| s.active && s.serves(host.as_deref()) && s.holds(path))
        .max_by_key(|(_, s)| (s.site_dir.len(), !s.domains.is_empty(), -s.sort))
        .map_or_else(|| default_index(sites), |(i, _)| i)
}

/// Site folders for `#SITE_DIR#` in infoblock address masks: an infoblock takes the folder
/// of the first of its sites (`sites`); without a link, the default site's folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteDirs {
    default: String,
    by_id: BTreeMap<String, String>,
}

impl SiteDirs {
    pub fn new(sites: &[SiteConfig]) -> Self {
        Self {
            default: sites
                .get(default_index(sites))
                .map(|s| s.site_dir.clone())
                .unwrap_or_default(),
            by_id: sites
                .iter()
                .map(|s| (s.id.clone(), s.site_dir.clone()))
                .collect(),
        }
    }

    /// One site with this folder, for tools and tests.
    pub fn single(dir: &str) -> Self {
        Self {
            default: dir.to_owned(),
            by_id: BTreeMap::new(),
        }
    }

    pub fn of(&self, header: &IblockHeader) -> &str {
        header
            .sites
            .first()
            .and_then(|id| self.by_id.get(id))
            .unwrap_or(&self.default)
    }
}

/// `site` in `bystrex.toml`: a `[site]` table or a `[[site]]` array.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<SiteConfig>, D::Error> {
    struct OneOrMany;
    impl<'de> Visitor<'de> for OneOrMany {
        type Value = Vec<SiteConfig>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a [site] table or a [[site]] array")
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            SiteConfig::deserialize(de::value::MapAccessDeserializer::new(map)).map(|s| vec![s])
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            Vec::deserialize(de::value::SeqAccessDeserializer::new(seq))
        }
    }
    d.deserialize_any(OneOrMany)
}

/// One site is written as a `[site]` table, several as a `[[site]]` array.
pub(crate) fn serialize<S: Serializer>(sites: &[SiteConfig], s: S) -> Result<S::Ok, S::Error> {
    match sites {
        [one] => one.serialize(s),
        many => many.serialize(s),
    }
}

pub(crate) fn default_list() -> Vec<SiteConfig> {
    vec![SiteConfig::default()]
}

pub mod check;
pub mod file;

pub use check::{is_id, is_template_name, problems};

#[cfg(test)]
mod tests;
