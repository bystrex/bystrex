//! Cached pages and their validity: a page is served only while the data
//! version, the site files and its age allow.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use bystrex_core::cache::CacheConfig;
use bystrex_db::changes::Changes;

/// A page rendered within this time after a data change is not stored: the
/// change may still be committing, and the page may show the data before it.
pub(crate) const GRACE_MS: u64 = 1000;

/// What a request may see: the data version and the site files version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    epoch: u64,
    site: u64,
    /// The request start, ms since the Unix epoch, and the last data change.
    started_ms: u64,
    changed_ms: u64,
}

#[derive(Debug)]
pub(crate) enum Kind {
    Page {
        status: StatusCode,
        headers: HeaderMap,
        body: Bytes,
    },
    /// The address answers with something that may not be shared: requests
    /// go straight to the site without waiting for each other.
    Pass,
}

#[derive(Debug)]
pub(crate) struct Entry {
    stamp: Stamp,
    stored: Instant,
    pub(crate) kind: Kind,
}

impl Entry {
    fn weight(&self, key: &str) -> u32 {
        let body = match &self.kind {
            Kind::Page { headers, body, .. } => body.len() + headers.len() * 64,
            Kind::Pass => 0,
        };
        u32::try_from(body + key.len() + 128).unwrap_or(u32::MAX)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

type Flight = Arc<tokio::sync::Mutex<()>>;

pub struct PageCache {
    pages: moka::sync::Cache<String, Arc<Entry>>,
    /// One render per address at a time; the others wait for its result.
    flights: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    /// Grows when the site files are reloaded.
    site: AtomicU64,
}

impl std::fmt::Debug for PageCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageCache")
            .field("entries", &self.pages.entry_count())
            .finish()
    }
}

impl PageCache {
    pub fn new(config: &CacheConfig) -> Self {
        let pages = moka::sync::Cache::builder()
            .max_capacity(config.size_mb.saturating_mul(1024 * 1024))
            .weigher(|key: &String, entry: &Arc<Entry>| entry.weight(key))
            .time_to_live(Duration::from_secs(config.ttl.max(1)))
            .build();
        Self {
            pages,
            flights: Mutex::new(HashMap::new()),
            site: AtomicU64::new(0),
        }
    }

    /// The site files changed: every stored page is out of date.
    pub fn site_reloaded(&self) {
        self.site.fetch_add(1, Ordering::AcqRel);
        self.pages.invalidate_all();
    }

    pub(crate) fn stamp(&self, changes: &Changes) -> Stamp {
        Stamp {
            changed_ms: changes.changed_at_ms(),
            epoch: changes.epoch(),
            site: self.site.load(Ordering::Acquire),
            started_ms: now_ms(),
        }
    }

    /// A stored entry still valid for a request with `now`.
    pub(crate) fn get(&self, key: &str, now: &Stamp, ttl: u64) -> Option<Arc<Entry>> {
        let entry = self.pages.get(key)?;
        let fresh = entry.stamp.epoch == now.epoch
            && entry.stamp.site == now.site
            && entry.stored.elapsed() < Duration::from_secs(ttl);
        if fresh {
            return Some(entry);
        }
        self.pages.invalidate(key);
        None
    }

    /// Stores an entry rendered with `before` if nothing changed meanwhile.
    pub(crate) fn put(&self, key: String, before: Stamp, after: &Stamp, kind: Kind) -> bool {
        let settled = before.started_ms >= before.changed_ms.saturating_add(GRACE_MS);
        if !settled || before.epoch != after.epoch || before.site != after.site {
            return false;
        }
        let entry = Entry {
            stamp: before,
            stored: Instant::now(),
            kind,
        };
        self.pages.insert(key, Arc::new(entry));
        true
    }

    /// The lock of one address: held while its page is rendered.
    pub(crate) fn flight(&self, key: &str) -> Flight {
        let mut map = self.flights.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(flight) = map.get(key).and_then(Weak::upgrade) {
            return flight;
        }
        if map.len() > 4096 {
            map.retain(|_, w| w.strong_count() > 0);
        }
        let flight = Flight::default();
        map.insert(key.to_owned(), Arc::downgrade(&flight));
        flight
    }
}
