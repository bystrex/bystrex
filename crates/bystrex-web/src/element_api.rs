//! Writing elements with events, as in Bitrix:
//! checks → `before:*` (may change fields or cancel) → the write and `after:*`
//! in one transaction. The "after" event of a failed write is queued too.
//! After the write the element is updated in the search index (search and smart filter).

use bystrex_core::events::EventCtx;
use bystrex_db::element_write;
use serde_json::{json, Map, Value};

use crate::clean_html::{self, HtmlTrust, StoredText};
use crate::indexer;
use crate::state::Inner;

const BEFORE_SAVE: &str = "before:element.save";
const AFTER_SAVE: &str = "after:element.save";
const BEFORE_DELETE: &str = "before:element.delete";
const AFTER_DELETE: &str = "after:element.delete";

/// Adds (`id = None`) or updates an element. `Ok(None)` means there is no element to update.
/// `Err` is a Bitrix error text (messages with `<br>`) or a database failure.
pub(crate) async fn save(
    inner: &Inner,
    id: Option<i64>,
    mut fields: Map<String, Value>,
    trust: HtmlTrust,
) -> Result<Option<i64>, String> {
    let db = &inner.db;
    let Some(prepared) = element_write::prepare(db, id, &fields)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if trust == HtmlTrust::Clean {
        clean_fields(inner, &prepared, id, &mut fields).await?;
    }
    let ctx = inner
        .bus
        .emit_sync(BEFORE_SAVE, EventCtx::new(prepared.event_data(&fields)))
        .await;
    // A handler may have changed fields; the core sets the service keys.
    let mut fields = match ctx.data.get("fields") {
        Some(Value::Object(changed)) => changed.clone(),
        _ => fields,
    };
    fields.remove("ID");
    if let Some(message) = prepared.message(ctx.cancelled.as_deref()) {
        prepared
            .reject(db, &fields, AFTER_SAVE, &message)
            .await
            .map_err(|e| e.to_string())?;
        inner.queue_notify.notify_one();
        return Err(message);
    }
    let sites = inner.site_dirs();
    let id = element_write::save(db, &prepared, &fields, &sites, Some(AFTER_SAVE))
        .await
        .map_err(|e| e.to_string())?;
    inner.queue_notify.notify_one();
    indexer::update_element(&inner.loaded(), db, id).await;
    Ok(Some(id))
}

/// HTML from an untrusted author goes through the allowlist (`clean_html`).
async fn clean_fields(
    inner: &Inner,
    prepared: &element_write::Prepared,
    id: Option<i64>,
    fields: &mut Map<String, Value>,
) -> Result<(), String> {
    let stored = match id {
        Some(id) => bystrex_db::elements::by_id(&inner.db, id)
            .await
            .map_err(|e| e.to_string())?,
        None => None,
    };
    let site = inner.loaded();
    let schema = prepared
        .iblock
        .as_deref()
        .and_then(|code| site.project.iblocks.iter().find(|s| s.code() == code));
    let stored = stored.as_ref().map(|row| StoredText {
        preview: (
            row.preview_text.as_deref(),
            row.preview_text_type.as_deref(),
        ),
        detail: (row.detail_text.as_deref(), row.detail_text_type.as_deref()),
    });
    clean_html::clean_element(fields, schema, stored);
    Ok(())
}

/// Deletes an element. A nonexistent one is a success, but the "before" event is still called.
pub(crate) async fn delete(inner: &Inner, id: i64) -> Result<(), String> {
    let db = &inner.db;
    let iblock = element_write::iblock_code_of(db, id)
        .await
        .map_err(|e| e.to_string())?;
    let ctx = inner
        .bus
        .emit_sync(
            BEFORE_DELETE,
            EventCtx::new(json!({ "iblock": iblock, "id": id })),
        )
        .await;
    if let Some(reason) = ctx.cancelled {
        return Err(if reason.is_empty() {
            "Unknown error.".into()
        } else {
            reason
        });
    }
    if element_write::delete(db, id, Some(AFTER_DELETE))
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        inner.queue_notify.notify_one();
        indexer::update_element(&inner.loaded(), db, id).await;
    }
    Ok(())
}
