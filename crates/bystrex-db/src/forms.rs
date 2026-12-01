//! Web form results. The form description lives in the file `forms/<code>.toml`
//! (`bystrex_core::forms`); the database holds only submitted values.

use bystrex_core::forms::{event_code, FormDef};
use bystrex_core::mail::Fields;
use serde::Serialize;
use sqlx::{FromRow, Sqlite};

use crate::error::DbError;
use crate::mail::{self, EventType, Kind, TemplateInput};
use crate::pool::Db;

#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
pub struct FormResult {
    pub id: i64,
    pub form_code: String,
    /// Field values, a JSON object.
    pub data: String,
    pub user_id: Option<i64>,
    pub created_at: String,
}

impl FormResult {
    pub fn fields(&self) -> Fields {
        serde_json::from_str(&self.data).unwrap_or_default()
    }
}

/// Saves a result and queues the `FORM_FILLING_<CODE>` email in one
/// transaction. The event type and email template are created on the first result.
/// Returns the result number and the mail event number.
pub async fn add(
    db: &Db,
    code: &str,
    form: &FormDef,
    fields: &Fields,
    user_id: Option<i64>,
) -> Result<(i64, i64), DbError> {
    ensure_event(db, code, form).await?;
    let mut tx = db.write().begin().await?;
    let (id, created): (i64, String) = sqlx::query_as(
        "INSERT INTO form_results (form_code, data, user_id) VALUES (?1, ?2, ?3) \
         RETURNING id, strftime('%d.%m.%Y %H:%M:%S', created_at, 'localtime')",
    )
    .bind(code)
    .bind(serde_json::to_string(fields)?)
    .bind(user_id)
    .fetch_one(&mut *tx)
    .await?;
    let mut letter = fields.clone();
    for value in letter.values_mut() {
        if let serde_json::Value::Array(items) = value {
            let joined: Vec<String> = items
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect();
            *value = joined.join(", ").into();
        }
    }
    letter.insert("RESULT_ID".into(), id.into());
    letter.insert("FORM_NAME".into(), form.name.clone().into());
    let user: Option<(String, String)> =
        sqlx::query_as("SELECT email, trim(name || ' ' || last_name) FROM users WHERE id = ?1")
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
    legacy_fields(&mut letter, code, form, id, &created, user_id, user);
    let mail_id = mail::send(&mut *tx, &event_code(code), &letter).await?;
    tx.commit().await?;
    Ok((id, mail_id))
}

/// The form's mail event type and, if the form sets `email_to`, the email template.
pub async fn ensure_event(db: &Db, code: &str, form: &FormDef) -> Result<(), DbError> {
    let event = event_code(code);
    if mail::event_type(db, &event).await?.is_some() {
        return Ok(());
    }
    mail::save_type(
        db,
        None,
        &EventType {
            code: event.clone(),
            name: format!("Web form \"{}\" was filled in", form.name),
            description: form.mail_description(),
            sort: 500,
        },
    )
    .await?;
    if let Some(to) = form.email_to.as_deref().filter(|t| !t.trim().is_empty()) {
        mail::save_template(
            db,
            None,
            Kind::Email,
            &TemplateInput {
                event_code: event,
                active: true,
                letter: form.default_letter(to.trim()),
            },
        )
        .await?;
    }
    Ok(())
}

/// Email fields under Bitrix names (`#RS_FORM_NAME#`, `#RS_RESULT_ID#`, …):
/// migrated `FORM_FILLING_*` email templates work without edits.
fn legacy_fields(
    letter: &mut Fields,
    code: &str,
    form: &FormDef,
    id: i64,
    created: &str,
    user_id: Option<i64>,
    user: Option<(String, String)>,
) {
    let (email, name) = user.unwrap_or_default();
    let form_id = form.id.map_or_else(|| code.to_owned(), |id| id.to_string());
    let pairs = [
        ("RS_FORM_ID", form_id),
        ("RS_FORM_NAME", form.name.clone()),
        ("RS_FORM_SID", code.to_owned()),
        ("RS_FORM_VARNAME", code.to_owned()),
        ("RS_RESULT_ID", id.to_string()),
        ("RS_DATE_CREATE", created.to_owned()),
        (
            "RS_USER_ID",
            user_id.map(|u| u.to_string()).unwrap_or_default(),
        ),
        ("RS_USER_EMAIL", email),
        ("RS_USER_NAME", name),
    ];
    for (key, value) in pairs {
        letter.entry(key.to_owned()).or_insert_with(|| value.into());
    }
    // `#<CODE>_RAW#` is the raw field value, as in Bitrix.
    let raw: Vec<(String, serde_json::Value)> = form
        .fields
        .iter()
        .filter_map(|f| {
            letter
                .get(&f.code)
                .map(|v| (format!("{}_RAW", f.code), v.clone()))
        })
        .collect();
    for (key, value) in raw {
        letter.entry(key).or_insert(value);
    }
}

const COLUMNS: &str = "id, form_code, data, user_id, created_at";

/// Form results, newest first.
pub async fn list(
    db: &Db,
    code: &str,
    limit: u32,
    offset: u32,
) -> Result<Vec<FormResult>, DbError> {
    Ok(sqlx::query_as::<Sqlite, FormResult>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM form_results WHERE form_code = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3"
    )))
    .bind(code)
    .bind(i64::from(limit))
    .bind(i64::from(offset))
    .fetch_all(db.read())
    .await?)
}

pub async fn count(db: &Db, code: &str) -> Result<i64, DbError> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM form_results WHERE form_code = ?1")
            .bind(code)
            .fetch_one(db.read())
            .await?,
    )
}

pub async fn get(db: &Db, id: i64) -> Result<Option<FormResult>, DbError> {
    Ok(
        sqlx::query_as::<Sqlite, FormResult>(sqlx::AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM form_results WHERE id = ?1"
        )))
        .bind(id)
        .fetch_optional(db.read())
        .await?,
    )
}

pub async fn delete(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM form_results WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Deletes all form results, when the form itself is deleted.
pub async fn delete_all(db: &Db, code: &str) -> Result<u64, DbError> {
    let done = sqlx::query("DELETE FROM form_results WHERE form_code = ?1")
        .bind(code)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected())
}
