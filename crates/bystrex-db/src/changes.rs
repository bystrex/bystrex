//! Data version for caches: a counter that grows on every committed write
//! that may change what a page shows. SQLite hooks on the write connection
//! report it, so no write path has to remember to reset a cache.
//!
//! Tables written on every visit or by background work (the queue,
//! journals, baskets) do not count: otherwise a page view would reset the
//! cache it was served from. A transaction in which no row of such a table
//! was seen counts always — this covers `WITHOUT ROWID` tables, a whole-table
//! `DELETE` and schema changes, which the row hook does not report. So writes
//! to the `WITHOUT ROWID` tables `sessions` and `sale_basket_coupons` count
//! too; they happen on sign-in and coupon entry, not on page views.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::sqlite::SqliteConnection;

/// Tables whose writes never change a page an anonymous visitor sees.
const VOLATILE: &[&str] = &[
    "login_devices",
    "event_queue",
    "event_log",
    "exchange_1c_log",
    "exchange_1c_sessions",
    "webhook_attempts",
    "webhook_deliveries",
    "mail_events",
    "form_results",
    "user_options",
    "sale_fusers",
    "sale_basket",
    "sale_basket_coupons",
    "sale_orders",
    "sale_order_lines",
    "sale_payments",
    "security_stop_list",
];

/// A read started within this time after a data change may not see it: the
/// change may still be committing. Its result is not kept.
pub const GRACE_MS: u64 = 1000;

/// The data version shared by all clones of a [`crate::Db`].
#[derive(Debug, Default)]
pub struct Changes {
    epoch: AtomicU64,
    /// Milliseconds since the Unix epoch of the last increase.
    at_ms: AtomicU64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Changes {
    /// The current version.
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    /// When the version last grew, in milliseconds since the Unix epoch.
    pub fn changed_at_ms(&self) -> u64 {
        self.at_ms.load(Ordering::Acquire)
    }

    /// The current version if the last change is older than [`GRACE_MS`]:
    /// a read started now sees every change counted in it.
    pub fn settled_epoch(&self) -> Option<u64> {
        let epoch = self.epoch();
        (now_ms() >= self.changed_at_ms().saturating_add(GRACE_MS)).then_some(epoch)
    }

    /// Counts a change made outside the database, for example a restore.
    pub fn bump(&self) {
        self.at_ms.store(now_ms(), Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Installs the hooks on a write connection.
    pub(crate) async fn watch(
        self: &Arc<Self>,
        conn: &mut SqliteConnection,
    ) -> Result<(), sqlx::Error> {
        let content = Arc::new(AtomicBool::new(false));
        let volatile = Arc::new(AtomicBool::new(false));
        let mut handle = conn.lock_handle().await?;
        {
            let (changes, content, volatile) = (self.clone(), content.clone(), volatile.clone());
            handle.set_update_hook(move |row| {
                if VOLATILE.contains(&row.table) {
                    volatile.store(true, Ordering::Relaxed);
                } else {
                    content.store(true, Ordering::Relaxed);
                    // Early as well: a page rendered during the write is not stored.
                    changes.bump();
                }
            });
        }
        {
            let (changes, content, volatile) = (self.clone(), content.clone(), volatile.clone());
            handle.set_commit_hook(move || {
                let content = content.swap(false, Ordering::Relaxed);
                let volatile = volatile.swap(false, Ordering::Relaxed);
                if content || !volatile {
                    changes.bump();
                }
                true
            });
        }
        handle.set_rollback_hook(move || {
            content.store(false, Ordering::Relaxed);
            volatile.store(false, Ordering::Relaxed);
        });
        Ok(())
    }
}
