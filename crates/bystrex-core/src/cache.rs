//! `[cache]`: the page cache for visitors who are not signed in.

use serde::{Deserialize, Serialize};

/// `[cache]` settings.
///
/// ```toml
/// [cache]
/// pages = true   # off by default
/// ttl = 60       # seconds a page may be served without a data change
/// size_mb = 64   # memory for cached pages
/// ```
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CacheConfig {
    /// Serve repeated anonymous `GET` requests from memory. A page is dropped
    /// as soon as data it may show changes. Plugins that make a page differ
    /// per visitor in `before:page.render` need it off.
    #[serde(default)]
    pub pages: bool,
    /// The longest time a page is served from memory, in seconds: it bounds
    /// staleness of time-dependent content (publication dates) and of writes
    /// made by another process.
    #[serde(default = "default_ttl")]
    pub ttl: u64,
    #[serde(default = "default_size")]
    pub size_mb: u64,
}

fn default_ttl() -> u64 {
    60
}

fn default_size() -> u64 {
    64
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            pages: false,
            ttl: default_ttl(),
            size_mb: default_size(),
        }
    }
}

impl CacheConfig {
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.ttl == 0 || self.ttl > 86_400 {
            out.push("[cache] ttl: from 1 to 86400 seconds".to_owned());
        }
        if self.size_mb == 0 || self.size_mb > 16_384 {
            out.push("[cache] size_mb: from 1 to 16384".to_owned());
        }
        out
    }
}
