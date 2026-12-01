//! Infoblock schema migrations: the plan (`bystrex schema plan`) and applying it.
//!
//! Properties are stored in the element's JSON, so a migration means checking and
//! rewriting values. A change that would lose values (removing a
//! property with data, changing the type, list values that no longer fit) is not applied
//! without confirmation: the database keeps the previous property description.

use bystrex_core::schema::{IblockSchema, PropertySchema};
use bystrex_core::schema_diff::{diff_properties, fit, fit_partial, PropChange};
use bystrex_core::sites::SiteDirs;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::error::DbError;
use crate::iblocks::{self, IblockRow};
use crate::pool::Db;

/// How many elements are rewritten in one transaction.
const BATCH: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    AddIblock,
    ChangeIblock,
    RemoveIblock,
    AddProperty,
    ChangeProperty,
    RemoveProperty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SchemaChange {
    pub iblock: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub property: Option<String>,
    pub action: Action,
    /// Changed description fields.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// How many elements will lose the value (for an infoblock, the elements in it).
    pub lost: i64,
    /// Applied only with `--allow-destructive`.
    pub destructive: bool,
}

/// The property description to keep in the database, and the infoblock changes.
pub(crate) struct IblockMigration {
    pub changes: Vec<SchemaChange>,
    pub properties: Vec<PropertySchema>,
}

/// What will change in the database if the schema from files is applied. Writes nothing.
pub async fn plan(db: &Db, schemas: &[IblockSchema]) -> Result<Vec<SchemaChange>, DbError> {
    let rows = iblocks::list(db).await?;
    let mut out = Vec::new();
    for schema in schemas {
        match rows.iter().find(|r| r.code == schema.code()) {
            None => out.push(change(
                schema.code(),
                None,
                Action::AddIblock,
                Vec::new(),
                0,
            )),
            Some(row) => out.extend(migrate(db, row, schema, Mode::Plan).await?.changes),
        }
    }
    for row in rows
        .iter()
        .filter(|r| schemas.iter().all(|s| s.code() != r.code))
    {
        out.push(removal(db, row).await?);
    }
    Ok(out)
}

/// Applies the schema: additive changes always, destructive ones with `allow_destructive`.
/// Extra infoblocks are deleted if they are empty or it is allowed. Returns
/// the changes that remained unapplied.
pub async fn apply(
    db: &Db,
    schemas: &[IblockSchema],
    sites: &SiteDirs,
    allow_destructive: bool,
) -> Result<Vec<SchemaChange>, DbError> {
    let mode = if allow_destructive {
        Mode::Destructive
    } else {
        Mode::Additive
    };
    iblocks::sync_with(db, schemas, sites, &[], mode).await?;
    let mut pending: Vec<SchemaChange> = plan(db, schemas)
        .await?
        .into_iter()
        .filter(|c| c.destructive)
        .collect();
    for row in iblocks::list(db).await? {
        if schemas.iter().any(|s| s.code() == row.code) {
            continue;
        }
        let removal = removal(db, &row).await?;
        if allow_destructive || !removal.destructive {
            remove_iblock(db, row.id).await?;
            pending.retain(|c| c != &removal);
        }
    }
    Ok(pending)
}

/// Plan for one infoblock: this is how the admin shows what will change after saving.
pub async fn plan_iblock(db: &Db, schema: &IblockSchema) -> Result<Vec<SchemaChange>, DbError> {
    match iblocks::by_code(db, schema.code()).await? {
        None => Ok(vec![change(
            schema.code(),
            None,
            Action::AddIblock,
            Vec::new(),
            0,
        )]),
        Some(row) => Ok(migrate(db, &row, schema, Mode::Plan).await?.changes),
    }
}

/// Applies the schema of one infoblock; other infoblocks are untouched.
/// Returns destructive changes that remained unapplied.
pub async fn apply_iblock(
    db: &Db,
    schema: &IblockSchema,
    sites: &SiteDirs,
    allow_destructive: bool,
) -> Result<Vec<SchemaChange>, DbError> {
    let mode = if allow_destructive {
        Mode::Destructive
    } else {
        Mode::Additive
    };
    iblocks::sync_with(db, std::slice::from_ref(schema), sites, &[], mode).await?;
    Ok(plan_iblock(db, schema)
        .await?
        .into_iter()
        .filter(|c| c.destructive)
        .collect())
}

/// Deletes an infoblock from the database. An infoblock with sections or elements is deleted only
/// with `allow_destructive`; otherwise a description of what would be lost is returned.
pub async fn remove_iblock_by_code(
    db: &Db,
    code: &str,
    allow_destructive: bool,
) -> Result<Option<SchemaChange>, DbError> {
    let Some(row) = iblocks::by_code(db, code).await? else {
        return Ok(None);
    };
    let removal = removal(db, &row).await?;
    if removal.destructive && !allow_destructive {
        return Ok(Some(removal));
    }
    remove_iblock(db, row.id).await?;
    Ok(None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Only count.
    Plan,
    /// Apply everything that does not lose data.
    Additive,
    /// Apply everything.
    Destructive,
}

fn change(
    iblock: &str,
    property: Option<&str>,
    action: Action,
    fields: Vec<String>,
    lost: i64,
) -> SchemaChange {
    let destructive = lost > 0
        && matches!(
            action,
            Action::ChangeProperty | Action::RemoveProperty | Action::RemoveIblock
        );
    SchemaChange {
        iblock: iblock.to_owned(),
        property: property.map(str::to_owned),
        action,
        fields,
        lost,
        destructive,
    }
}

async fn removal(db: &Db, row: &IblockRow) -> Result<SchemaChange, DbError> {
    let (elements, sections): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM elements WHERE iblock_id = ?1), \
                (SELECT COUNT(*) FROM sections WHERE iblock_id = ?1)",
    )
    .bind(row.id)
    .fetch_one(db.read())
    .await?;
    let mut removal = change(&row.code, None, Action::RemoveIblock, Vec::new(), elements);
    removal.destructive = elements + sections > 0;
    Ok(removal)
}

async fn remove_iblock(db: &Db, id: i64) -> Result<(), DbError> {
    let mut tx = db.write().begin().await?;
    sqlx::query(
        "DELETE FROM legacy_paths WHERE \
           (kind = 'element' AND entity_id IN (SELECT id FROM elements WHERE iblock_id = ?1)) \
           OR (kind = 'section' AND entity_id IN (SELECT id FROM sections WHERE iblock_id = ?1))",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM iblocks WHERE id = ?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Compares the applied infoblock schema with the file; outside plan mode
/// rewrites element values where allowed.
pub(crate) async fn migrate(
    db: &Db,
    row: &IblockRow,
    schema: &IblockSchema,
    mode: Mode,
) -> Result<IblockMigration, DbError> {
    let stored: Value = serde_json::from_str(&row.schema_json).unwrap_or(Value::Null);
    let old: Vec<PropertySchema> =
        serde_json::from_value(stored["properties"].clone()).unwrap_or_default();
    let mut properties = schema.properties.clone();
    let mut changes = Vec::new();

    let header = header_fields(&stored, schema);
    if !header.is_empty() && stored.is_object() {
        changes.push(change(schema.code(), None, Action::ChangeIblock, header, 0));
    }
    for (code, prop_change) in diff_properties(&old, &schema.properties) {
        let new = schema.property(&code);
        let (action, fields) = match &prop_change {
            PropChange::Added => (Action::AddProperty, Vec::new()),
            PropChange::Removed => (Action::RemoveProperty, Vec::new()),
            PropChange::Values(f) | PropChange::Described(f) => (
                Action::ChangeProperty,
                f.iter().map(|s| (*s).to_owned()).collect(),
            ),
        };
        let lost = if prop_change.touches_values() {
            rewrite(db, row.id, &code, new, mode).await?
        } else {
            0
        };
        let item = change(schema.code(), Some(&code), action, fields, lost);
        if item.destructive && mode != Mode::Destructive {
            // Data is left alone: the database keeps the previous property description.
            if let Some(before) = old.iter().find(|o| o.code == code) {
                match properties.iter_mut().find(|p| p.code == code) {
                    Some(slot) => *slot = before.clone(),
                    None => properties.push(before.clone()),
                }
            }
        }
        changes.push(item);
    }
    Ok(IblockMigration {
        changes,
        properties,
    })
}

/// Header fields that differ from the applied ones.
fn header_fields(stored: &Value, schema: &IblockSchema) -> Vec<String> {
    let Ok(Value::Object(new)) = serde_json::to_value(schema) else {
        return Vec::new();
    };
    let empty = Map::new();
    let old = stored.as_object().unwrap_or(&empty);
    let mut keys: Vec<&String> = new.keys().chain(old.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| *k != "properties" && new.get(*k) != old.get(*k))
        .cloned()
        .collect()
}

/// Property values of the infoblock's elements under the new description (`None` means the property was removed).
/// Returns how many elements lose the value fully or partly.
/// Rewrites if nothing is lost or the mode allows it.
async fn rewrite(
    db: &Db,
    iblock_id: i64,
    code: &str,
    new: Option<&PropertySchema>,
    mode: Mode,
) -> Result<i64, DbError> {
    let path = format!("$.\"{code}\"");
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, props FROM elements WHERE iblock_id = ?1 AND json_type(props, ?2) IS NOT NULL",
    )
    .bind(iblock_id)
    .bind(&path)
    .fetch_all(db.read())
    .await?;
    let mut lost = 0;
    let mut updates = Vec::new();
    for (id, props) in rows {
        let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(&props) else {
            continue;
        };
        let value = map.get(code).cloned().unwrap_or(Value::Null);
        if value.is_null() {
            continue;
        }
        let exact = new.and_then(|p| fit(p, &value));
        if exact.is_none() {
            lost += 1;
        }
        let fitted = exact.or_else(|| new.and_then(|p| fit_partial(p, &value)));
        if fitted.as_ref() == Some(&value) {
            continue;
        }
        match fitted {
            Some(v) => map.insert(code.to_owned(), v),
            None => map.remove(code),
        };
        updates.push((id, Value::Object(map).to_string()));
    }
    let allowed = match mode {
        Mode::Plan => false,
        Mode::Additive => lost == 0,
        Mode::Destructive => true,
    };
    if allowed {
        for chunk in updates.chunks(BATCH) {
            let mut tx = db.write().begin().await?;
            for (id, props) in chunk {
                sqlx::query("UPDATE elements SET props = ?1 WHERE id = ?2")
                    .bind(props)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
        }
    }
    Ok(lost)
}
