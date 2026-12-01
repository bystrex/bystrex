//! Batch elements known in advance: one query per infoblock at the start
//! of the batch instead of a query per element. The knowledge is kept only for
//! infoblocks loaded at the start of the batch and is updated after every
//! element write; for others `put_element` asks the database itself.

use std::collections::{HashMap, HashSet};

use bystrex_core::migrate::{ElementRecord, Record};
use sqlx::SqliteConnection;

use super::iblock_id;
use crate::error::DbError;

#[derive(Default)]
pub(super) struct Known {
    iblocks: HashSet<i64>,
    /// (infoblock, xml_id) → (id, code) of existing elements.
    by_xml: HashMap<(i64, String), (i64, String)>,
    /// (infoblock, code) → xml_id of elements with this code (`None` means an element without xml_id).
    by_code: HashMap<(i64, String), Vec<Option<String>>>,
}

/// What is known about an element before writing: the same as the query in `put_element` gives.
pub(super) struct Before {
    pub existing: Option<i64>,
    pub old_code: Option<String>,
    pub base_taken: bool,
}

fn element(record: &Record) -> Option<&ElementRecord> {
    match record {
        Record::Element(e) => Some(e),
        Record::Offer(o) => Some(&o.element),
        _ => None,
    }
}

impl Known {
    /// Loads the batch elements and the owners of their codes.
    pub(super) async fn load(
        &mut self,
        conn: &mut SqliteConnection,
        batch: &[Record],
        cache: &mut HashMap<String, i64>,
    ) -> Result<(), DbError> {
        self.forget();
        let mut wanted: HashMap<&str, (Vec<&str>, Vec<&str>)> = HashMap::new();
        for e in batch.iter().filter_map(element) {
            let entry = wanted.entry(&e.iblock).or_default();
            entry.0.push(&e.xml_id);
            entry.1.push(&e.code);
        }
        for (code, (xml_ids, codes)) in wanted {
            let Some(iblock) = iblock_id(conn, code, cache).await? else {
                continue;
            };
            let rows: Vec<(i64, Option<String>, String)> = sqlx::query_as(
                // Two index lookups rather than OR: with OR SQLite would read the whole table.
                "SELECT id, xml_id, code FROM elements WHERE iblock_id = ?1 \
                   AND xml_id IN (SELECT value FROM json_each(?2)) \
                 UNION SELECT id, xml_id, code FROM elements WHERE iblock_id = ?1 \
                   AND code IN (SELECT value FROM json_each(?3))",
            )
            .bind(iblock)
            .bind(serde_json::to_string(&xml_ids)?)
            .bind(serde_json::to_string(&codes)?)
            .fetch_all(&mut *conn)
            .await?;
            for (id, xml_id, code) in rows {
                self.remember(iblock, id, xml_id, code);
            }
            self.iblocks.insert(iblock);
        }
        Ok(())
    }

    /// Forget everything: elements changed bypassing `put_element`.
    pub(super) fn forget(&mut self) {
        self.iblocks.clear();
        self.by_xml.clear();
        self.by_code.clear();
    }

    fn remember(&mut self, iblock: i64, id: i64, xml_id: Option<String>, code: String) {
        if let Some(xml) = &xml_id {
            self.by_xml
                .insert((iblock, xml.clone()), (id, code.clone()));
        }
        self.by_code.entry((iblock, code)).or_default().push(xml_id);
    }

    /// `None` means the infoblock is not loaded; ask the database.
    pub(super) fn before(&self, iblock: i64, xml_id: &str, code: &str) -> Option<Before> {
        if !self.iblocks.contains(&iblock) {
            return None;
        }
        let found = self.by_xml.get(&(iblock, xml_id.to_owned()));
        let base_taken = self
            .by_code
            .get(&(iblock, code.to_owned()))
            .is_some_and(|owners| owners.iter().any(|x| x.as_deref() != Some(xml_id)));
        Some(Before {
            existing: found.map(|(id, _)| *id),
            old_code: found.map(|(_, c)| c.clone()),
            base_taken,
        })
    }

    /// The element was written with the code `code`.
    pub(super) fn written(&mut self, iblock: i64, id: i64, xml_id: &str, code: &str) {
        if !self.iblocks.contains(&iblock) {
            return;
        }
        let key = (iblock, xml_id.to_owned());
        if let Some((_, old)) = self.by_xml.get(&key) {
            if let Some(owners) = self.by_code.get_mut(&(iblock, old.clone())) {
                owners.retain(|x| x.as_deref() != Some(xml_id));
            }
        }
        self.remember(iblock, id, Some(xml_id.to_owned()), code.to_owned());
    }
}
