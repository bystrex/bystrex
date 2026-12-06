//! `bystrex.toml`: site settings.

use serde::{Deserialize, Serialize};

pub use crate::sites::{SiteConfig, DEFAULT_TEMPLATE, DEFAULT_TIMEZONE};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// `[site]` or several `[[site]]`.
    #[serde(
        default = "crate::sites::default_list",
        rename = "site",
        deserialize_with = "crate::sites::deserialize",
        serialize_with = "crate::sites::serialize"
    )]
    pub sites: Vec<SiteConfig>,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub modules: ModulesConfig,
    #[serde(default)]
    pub search: SearchConfig,
    #[serde(default)]
    pub mail: crate::mail::MailConfig,
    #[serde(default)]
    pub sms: crate::mail::SmsConfig,
    #[serde(default)]
    pub security: crate::security::SecurityConfig,
    #[serde(default)]
    pub exchange_1c: crate::exchange_1c::ExchangeConfig,
    #[serde(default)]
    pub payment: crate::payment::PaymentConfig,
    #[serde(default)]
    pub feed: FeedConfig,
    #[serde(default)]
    pub webhooks: WebhooksConfig,
    #[serde(default)]
    pub delivery: crate::delivery::DeliveryConfig,
    #[serde(default)]
    pub https: crate::https::HttpsConfig,
    #[serde(default)]
    pub cache: crate::cache::CacheConfig,
}

/// `[webhooks]`: outgoing notifications. Addresses of the internal network are
/// refused unless listed in `allow` (exact IP addresses, for example a service
/// on the same host).
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct WebhooksConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<std::net::IpAddr>,
}

/// `[feed]`: the YML product feed for marketplaces and price aggregators.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FeedConfig {
    /// The feed address, for example the former `/bitrix/catalog_export/yandex.php`;
    /// without it there is no feed. Requires the catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yml: Option<String>,
    /// `<company>` of the feed; the site name by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
}

/// Site search. Without `url` there is no search page; the filter index is built anyway.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SearchConfig {
    /// Search page address, for example `/search/`. The template is the site template's `search.html`.
    #[serde(default)]
    pub url: Option<String>,
    /// Results per page; 50 by default, as in Bitrix.
    #[serde(default)]
    pub page_size: Option<usize>,
    /// Retry the query in the other keyboard layout ("ghbdtn" → "привет"); on by default.
    #[serde(default)]
    pub detect_layout: Option<bool>,
    /// How many titles in the search suggestion (`?ajax_call=y`); 5 by default.
    #[serde(default)]
    pub suggest_size: Option<usize>,
}

impl SearchConfig {
    pub fn page_size(&self) -> usize {
        self.page_size.unwrap_or(50).clamp(1, 500)
    }

    pub fn detect_layout(&self) -> bool {
        self.detect_layout.unwrap_or(true)
    }

    pub fn suggest_size(&self) -> usize {
        self.suggest_size.unwrap_or(5).clamp(1, 50)
    }
}

/// `+03:00`, `-05:30`, `+3`, `UTC`, `Z` → seconds.
pub fn parse_offset(text: &str) -> Option<i32> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("utc") || text == "Z" {
        return Some(0);
    }
    let (sign, rest) = match text.split_at_checked(1)? {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = rest.split_once(':').unwrap_or((rest, "0"));
    let (hours, minutes): (i32, i32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours <= 14 && (0..60).contains(&minutes)).then_some(sign * (hours * 3600 + minutes * 60))
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Prometheus-format metrics at `/metrics`; close the address from outside at the proxy.
    #[serde(default)]
    pub metrics: bool,
}

/// Pluggable modules. Without modules the core has no catalog or orders.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModulesConfig {
    #[serde(default)]
    pub catalog: bool,
    #[serde(default)]
    pub shop: bool,
    /// 1C exchange at `/bitrix/admin/1c_exchange.php`; requires `catalog`.
    #[serde(default)]
    pub exchange_1c: bool,
    /// Disabled third-party modules (`local/modules/<id>/`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
}

fn default_bind() -> String {
    "127.0.0.1:8080".to_owned()
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: default_bind(),
            metrics: false,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sites: crate::sites::default_list(),
            server: ServerConfig::default(),
            modules: ModulesConfig::default(),
            search: SearchConfig::default(),
            mail: crate::mail::MailConfig::default(),
            sms: crate::mail::SmsConfig::default(),
            security: crate::security::SecurityConfig::default(),
            exchange_1c: crate::exchange_1c::ExchangeConfig::default(),
            payment: crate::payment::PaymentConfig::default(),
            feed: FeedConfig::default(),
            webhooks: WebhooksConfig::default(),
            delivery: crate::delivery::DeliveryConfig::default(),
            https: crate::https::HttpsConfig::default(),
            cache: crate::cache::CacheConfig::default(),
        }
    }
}

/// Fallback site for an empty list: `bystrex check` will report an error.
static FALLBACK_SITE: std::sync::LazyLock<SiteConfig> =
    std::sync::LazyLock::new(SiteConfig::default);

impl Config {
    /// The default site.
    pub fn site(&self) -> &SiteConfig {
        self.sites
            .get(crate::sites::default_index(&self.sites))
            .unwrap_or(&FALLBACK_SITE)
    }

    /// Index of the request's site in `sites`.
    pub fn site_index(&self, host: Option<&str>, path: &str) -> usize {
        crate::sites::resolve(&self.sites, host, path)
    }

    /// The site by index from `site_index`; outside the list, the default site.
    pub fn site_at(&self, index: usize) -> &SiteConfig {
        self.sites.get(index).unwrap_or_else(|| self.site())
    }

    /// A site by ID.
    pub fn site_by_id(&self, id: &str) -> Option<&SiteConfig> {
        self.sites.iter().find(|s| s.id == id)
    }

    /// Site folders for `#SITE_DIR#` in infoblock addresses.
    pub fn site_dirs(&self) -> crate::sites::SiteDirs {
        crate::sites::SiteDirs::new(&self.sites)
    }

    /// All site templates: main ones and those from conditions.
    pub fn templates(&self) -> std::collections::BTreeSet<String> {
        self.sites
            .iter()
            .flat_map(|s| {
                std::iter::once(s.template().to_owned())
                    .chain(s.template_rule.iter().map(|r| r.template.clone()))
            })
            .collect()
    }

    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Semantic errors that TOML parsing does not catch.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.server.bind.parse::<std::net::SocketAddr>().is_err() {
            out.push(format!(
                "server.bind = \"{}\" — expected an address like 127.0.0.1:8080",
                self.server.bind
            ));
        }
        out.extend(crate::sites::problems(&self.sites));
        if self.mail.transport == crate::mail::MailTransport::Smtp
            && self
                .mail
                .smtp
                .as_ref()
                .is_none_or(|s| s.host.trim().is_empty())
        {
            out.push(
                "mail.transport = \"smtp\" — a [mail.smtp] section with host is required"
                    .to_owned(),
            );
        }
        out.extend(self.security.problems());
        out.extend(self.exchange_1c.problems());
        if let Some(url) = &self.search.url {
            if !url.starts_with('/') || !url.ends_with('/') {
                out.push(format!(
                    "search.url = \"{url}\" — expected a path like /search/"
                ));
            }
        }
        if self.modules.shop && !self.modules.catalog {
            out.push("modules.shop requires modules.catalog = true".to_owned());
        }
        out.extend(self.https.problems());
        out.extend(self.cache.problems());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::parse_offset;

    #[test]
    fn offsets() {
        assert_eq!(parse_offset("+03:00"), Some(10_800));
        assert_eq!(parse_offset("-05:30"), Some(-19_800));
        assert_eq!(parse_offset("+3"), Some(10_800));
        assert_eq!(parse_offset("UTC"), Some(0));
        assert_eq!(parse_offset("Europe/Moscow"), None);
        assert_eq!(parse_offset("+03:75"), None);
    }
}
