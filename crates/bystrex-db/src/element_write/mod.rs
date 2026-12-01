//! Adding, updating and deleting elements with Bitrix checks and error
//! texts.
//!
//! The order is the same as in the previous system: `prepare` checks fields and collects errors,
//! the caller runs the "before" event (it may change fields or cancel the write),
//! then `save` writes the element and queues the "after" event in the same transaction.

mod check;
mod input;
mod store;

use bystrex_core::sites::SiteDirs;
use serde_json::{json, Map, Value};

use crate::error::DbError;
use crate::pool::Db;
use crate::queue;

pub use store::{delete, iblock_code_of};

/// Fields that passed (or failed) the checks, ready for the "before" event.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// ID of the element being updated; `None` means an add.
    pub id: Option<i64>,
    /// The element's infoblock, if found.
    pub iblock_id: Option<i64>,
    pub iblock: Option<String>,
    /// Messages of the built-in checks in Bitrix order.
    pub errors: Vec<String>,
}

impl Prepared {
    /// Event data: `{ iblock, id, fields }`; fields hold the passed ones plus `IBLOCK_ID` and `ID`.
    pub fn event_data(&self, fields: &Map<String, Value>) -> Value {
        let mut fields = fields.clone();
        if let Some(iblock) = self.iblock_id {
            fields.insert("IBLOCK_ID".into(), json!(iblock));
        }
        if let Some(id) = self.id {
            fields.insert("ID".into(), json!(id));
        }
        json!({ "iblock": self.iblock, "id": self.id, "fields": fields })
    }

    /// Bitrix error text: check and refusal messages, each ending with `<br>`.
    pub fn message(&self, cancelled: Option<&str>) -> Option<String> {
        let refused = cancelled.map(|r| if r.is_empty() { "Unknown error." } else { r });
        let all: Vec<&str> = self
            .errors
            .iter()
            .map(String::as_str)
            .chain(refused)
            .collect();
        (!all.is_empty()).then(|| all.iter().map(|m| format!("{m}<br>")).collect())
    }

    /// Queues the "after" event of a failed write: `result: false` and the error text.
    pub async fn reject(
        &self,
        db: &Db,
        fields: &Map<String, Value>,
        after: &str,
        message: &str,
    ) -> Result<(), DbError> {
        let mut data = self.event_data(fields);
        data["result"] = json!(false);
        data["message"] = json!(message);
        queue::push(db.write(), after, &data).await?;
        Ok(())
    }
}

/// Checks the fields of an add (`id = None`) or an update.
/// `None` means the element being updated does not exist: Bitrix refuses without events or text.
pub async fn prepare(
    db: &Db,
    id: Option<i64>,
    fields: &Map<String, Value>,
) -> Result<Option<Prepared>, DbError> {
    check::prepare(db, id, fields).await
}

/// Writes the element and in the same transaction queues the `after` event
/// with the data `{ iblock, id, fields, result }`. Returns the element ID.
pub async fn save(
    db: &Db,
    prepared: &Prepared,
    fields: &Map<String, Value>,
    sites: &SiteDirs,
    after: Option<&str>,
) -> Result<i64, DbError> {
    if let Some(message) = prepared.message(None) {
        return Err(DbError::InvalidArgument(message));
    }
    let Some(iblock_id) = prepared.iblock_id else {
        return Err(DbError::InvalidArgument(
            "Invalid information block code.<br>".into(),
        ));
    };
    store::save(db, prepared, iblock_id, fields, sites, after).await
}
