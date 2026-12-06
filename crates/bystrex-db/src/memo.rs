//! Read results kept in memory while the data they came from is unchanged:
//! a lookup made on every request (an address, an infoblock, a list for a
//! block) is answered without a database round trip.
//!
//! A value is valid while the data version ([`Changes`]) stays the same and
//! for at most [`MAX_AGE`]: the age bounds what the version does not see,
//! writes by another process and publication dates coming due. A value read
//! right after a change, or while one was made, is not kept: the read may
//! have seen the data before the change.

use std::hash::Hash;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::changes::Changes;
use crate::Db;

/// The longest a value is used.
pub const MAX_AGE: Duration = Duration::from_secs(2);

struct Slot<V> {
    epoch: u64,
    at: Instant,
    weight: u32,
    value: V,
}

/// A bounded map of read results, dropped as a whole on a data change.
pub struct Memo<K, V> {
    slots: moka::sync::Cache<K, Arc<Slot<V>>>,
    changes: Arc<Changes>,
}

impl<K, V> std::fmt::Debug for Memo<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Memo")
            .field("entries", &self.slots.entry_count())
            .finish()
    }
}

impl<K, V> Memo<K, V>
where
    K: Hash + Eq + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    /// A memo of at most `bytes` of values (as weighed by [`Memo::get_or`])
    /// over the data of `db`.
    pub fn new(db: &Db, bytes: u64) -> Self {
        Self {
            slots: moka::sync::Cache::builder()
                .max_capacity(bytes)
                .weigher(|_, slot: &Arc<Slot<V>>| slot.weight)
                .time_to_live(MAX_AGE)
                .build(),
            changes: db.changes_arc(),
        }
    }

    /// The kept value for `key`, if still valid.
    pub fn get(&self, key: &K) -> Option<V> {
        let slot = self.slots.get(key)?;
        (slot.epoch == self.changes.epoch() && slot.at.elapsed() < MAX_AGE)
            .then(|| slot.value.clone())
    }

    /// The value for `key`: the kept one or the one `load` reads. `weigh`
    /// gives the approximate size of a read value in bytes.
    pub async fn get_or<E, F>(
        &self,
        key: K,
        weigh: impl FnOnce(&V) -> usize,
        load: F,
    ) -> Result<V, E>
    where
        F: std::future::Future<Output = Result<V, E>>,
    {
        if let Some(value) = self.get(&key) {
            return Ok(value);
        }
        let before = self.changes.settled_epoch();
        let value = load.await?;
        self.keep(key, before, weigh, &value);
        Ok(value)
    }

    /// [`Memo::get_or`] for a blocking read.
    pub fn get_or_blocking<E>(
        &self,
        key: K,
        weigh: impl FnOnce(&V) -> usize,
        load: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        if let Some(value) = self.get(&key) {
            return Ok(value);
        }
        let before = self.changes.settled_epoch();
        let value = load()?;
        self.keep(key, before, weigh, &value);
        Ok(value)
    }

    /// Keeps a value read with data version `before` if it is still current.
    fn keep(&self, key: K, before: Option<u64>, weigh: impl FnOnce(&V) -> usize, value: &V) {
        let Some(epoch) = before.filter(|e| *e == self.changes.epoch()) else {
            return;
        };
        let slot = Slot {
            epoch,
            at: Instant::now(),
            weight: u32::try_from(weigh(value).saturating_add(64)).unwrap_or(u32::MAX),
            value: value.clone(),
        };
        self.slots.insert(key, Arc::new(slot));
    }
}

/// The approximate size of a JSON value in bytes, for [`Memo::get_or`].
pub fn json_weight(value: &serde_json::Value) -> usize {
    use serde_json::Value;
    match value {
        Value::String(s) => s.len() + 24,
        Value::Array(items) => items.iter().map(json_weight).sum::<usize>() + 24,
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| k.len() + 32 + json_weight(v))
            .sum::<usize>(),
        _ => 16,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    async fn settled() -> (Db, Memo<u32, u32>) {
        let db = Db::memory().await.unwrap();
        let memo = Memo::new(&db, 1 << 20);
        tokio::time::sleep(Duration::from_millis(crate::changes::GRACE_MS + 100)).await;
        (db, memo)
    }

    fn load(value: u32) -> impl FnOnce() -> Result<u32, ()> {
        move || Ok(value)
    }

    #[tokio::test]
    async fn keeps_until_the_data_changes() {
        let (db, memo) = settled().await;
        assert_eq!(memo.get_or_blocking(1, |_| 4, load(10)), Ok(10));
        assert_eq!(memo.get_or_blocking(1, |_| 4, load(11)), Ok(10));
        db.changes().bump();
        assert_eq!(memo.get(&1), None);
        // Right after a change nothing is kept: the read may predate it.
        assert_eq!(memo.get_or_blocking(1, |_| 4, load(12)), Ok(12));
        assert_eq!(memo.get_or_blocking(1, |_| 4, load(13)), Ok(13));
    }

    #[tokio::test]
    async fn a_change_during_the_read_is_not_kept() {
        let (db, memo) = settled().await;
        let read = || {
            db.changes().bump();
            Ok::<_, ()>(20)
        };
        assert_eq!(memo.get_or_blocking(2, |_| 4, read), Ok(20));
        assert_eq!(memo.get(&2), None);
    }
}
