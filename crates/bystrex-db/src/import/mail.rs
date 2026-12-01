//! Importing mail event types and templates (the `mail_type` and
//! `mail_template` records, see `bystrex_core::migrate_mail`). A type is recognized by code,
//! a template by `xml_id`: a repeated import updates rather than multiplies.

use bystrex_core::migrate_mail::{
    php_note, replaced_note, MailKind, MailTemplateRecord, MailTypeRecord,
};
use sqlx::SqliteConnection;

use super::Put;
use crate::mail::is_code;

/// Core migration: the previous system's template key.
pub(crate) const SCHEMA: &str = "
ALTER TABLE mail_templates ADD COLUMN xml_id TEXT;
CREATE UNIQUE INDEX mail_templates_xml_id ON mail_templates(xml_id) WHERE xml_id IS NOT NULL;
";

/// The event code in Bitrix is compared case-insensitively (`FORM_FILLING_<SID>`
/// with a lowercase SID); in Bystrex it is uppercase.
fn event_code(code: &str) -> Option<String> {
    let code = code.trim().to_ascii_uppercase();
    is_code(&code).then_some(code)
}

pub(super) async fn put_type(conn: &mut SqliteConnection, r: &MailTypeRecord) -> Put {
    let Some(code) = event_code(&r.code) else {
        return Ok(Err("event code: Latin letters, digits and _".into()));
    };
    if let Some(why) = r.invalid() {
        return Ok(Err(why));
    }
    let existed: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_event_types WHERE code = ?1)")
            .bind(&code)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query(
        "INSERT INTO mail_event_types (code, name, description, sort) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(code) DO UPDATE SET name = excluded.name, \
         description = excluded.description, sort = excluded.sort",
    )
    .bind(&code)
    .bind(r.name.trim())
    .bind(&r.description)
    .bind(r.sort)
    .execute(&mut *conn)
    .await?;
    Ok(Ok(!existed))
}

/// Writes a template; checklist lines go to `notes`.
pub(super) async fn put_template(
    conn: &mut SqliteConnection,
    r: &MailTemplateRecord,
    notes: &mut Vec<String>,
) -> Put {
    let Some(event) = event_code(&r.event) else {
        return Ok(Err("event code: Latin letters, digits and _".into()));
    };
    if let Some(why) = r.invalid() {
        return Ok(Err(why));
    }
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_event_types WHERE code = ?1)")
            .bind(&event)
            .fetch_one(&mut *conn)
            .await?;
    if !known {
        return Ok(Err(format!("event type {event} not found")));
    }
    let php = r.has_php();
    if php {
        notes.push(php_note(r));
    }
    let xml_id = r.xml_id.trim();
    let id: Option<i64> = sqlx::query_scalar("SELECT id FROM mail_templates WHERE xml_id = ?1")
        .bind(xml_id)
        .fetch_optional(&mut *conn)
        .await?;
    let query = match id {
        Some(_) => {
            "UPDATE mail_templates SET event_code = ?1, kind = ?2, active = ?3, email_from = ?4, \
             email_to = ?5, cc = ?6, bcc = ?7, subject = ?8, body = ?9, body_html = ?10, \
             updated_at = datetime('now') WHERE xml_id = ?11"
        }
        None => {
            "INSERT INTO mail_templates (event_code, kind, active, email_from, email_to, cc, bcc, \
             subject, body, body_html, xml_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        }
    };
    sqlx::query(query)
        .bind(&event)
        .bind(r.kind.as_str())
        .bind(r.active && !php)
        .bind(r.from.trim())
        .bind(r.to.trim())
        .bind(r.cc.trim())
        .bind(r.bcc.trim())
        .bind(&r.subject)
        .bind(&r.body)
        .bind(r.html && r.kind == MailKind::Email)
        .bind(xml_id)
        .execute(&mut *conn)
        .await?;
    // Templates created without migration are no longer sent for this event.
    let replaced = sqlx::query(
        "UPDATE mail_templates SET active = 0, updated_at = datetime('now') \
         WHERE event_code = ?1 AND kind = ?2 AND xml_id IS NULL AND active = 1",
    )
    .bind(&event)
    .bind(r.kind.as_str())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if replaced > 0 {
        notes.push(replaced_note(&event, r.kind, replaced));
    }
    Ok(Ok(id.is_none()))
}
