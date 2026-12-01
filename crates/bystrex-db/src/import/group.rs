//! Importing user groups (the `group` record, see
//! `bystrex_core::migrate_group`). A group is recognized by its previous ID
//! (`legacy_id`); a new one gets the same ID if it is free. Module permissions
//! are replaced as a whole; no permissions are written for "Administrators", since they
//! always have full access.

use std::collections::HashMap;

use bystrex_core::migrate_group::{
    code_note, everyone_note, iblock_note, is_group_code, is_letter, moved_note, GroupRecord,
    IblockRightsRecord, EVERYONE_MAX, EVERYONE_WHY,
};
use sqlx::SqliteConnection;

use super::Put;
use crate::groups::{ADMINS, EVERYONE};

/// Core migration: the group ID in the previous system; system groups match.
pub(crate) const SCHEMA: &str = "
ALTER TABLE access_groups ADD COLUMN legacy_id INTEGER;
CREATE UNIQUE INDEX access_groups_legacy ON access_groups(legacy_id) WHERE legacy_id IS NOT NULL;
UPDATE access_groups SET legacy_id = id WHERE id IN (1, 2);
";

/// ID of a new group: the previous one if free, otherwise the database picks one.
async fn free_id(conn: &mut SqliteConnection, legacy: i64) -> Result<Option<i64>, sqlx::Error> {
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM access_groups WHERE id = ?1)")
            .bind(legacy)
            .fetch_one(&mut *conn)
            .await?;
    Ok((!taken).then_some(legacy))
}

/// Writes a group and its permissions; checklist lines go to `notes`.
pub(super) async fn put(
    conn: &mut SqliteConnection,
    r: &GroupRecord,
    notes: &mut Vec<String>,
) -> Put {
    if let Some(why) = r.invalid() {
        return Ok(Err(why));
    }
    let (mut rights, mut dropped) = r.rights();
    notes.append(&mut dropped);
    if r.id == EVERYONE {
        rights.retain(|(module, letter)| {
            let keep = letter.as_str() <= EVERYONE_MAX;
            if !keep {
                notes.push(everyone_note(module, letter));
            }
            keep
        });
    }
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT id FROM access_groups WHERE legacy_id = ?1")
            .bind(r.id)
            .fetch_optional(&mut *conn)
            .await?;
    let id = if r.id == ADMINS || r.id == EVERYONE {
        // System groups stay their own: only permissions change.
        r.id
    } else {
        let code = match r.code.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) => {
                let used: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM access_groups WHERE code = ?1 \
                     AND legacy_id IS NOT ?2)",
                )
                .bind(c)
                .bind(r.id)
                .fetch_one(&mut *conn)
                .await?;
                if is_group_code(c) && !used {
                    Some(c)
                } else {
                    notes.push(code_note(r.id, c));
                    None
                }
            }
            None => None,
        };
        let wanted = match existing {
            Some(id) => Some(id),
            None => free_id(conn, r.id).await?,
        };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO access_groups (id, legacy_id, code, name, description, active, sort) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT(id) DO UPDATE SET code = excluded.code, name = excluded.name, \
             description = excluded.description, active = excluded.active, \
             sort = excluded.sort, updated_at = datetime('now') \
             RETURNING id",
        )
        .bind(wanted)
        .bind(r.id)
        .bind(code)
        .bind(r.name.trim())
        .bind(r.description.trim())
        .bind(r.active)
        .bind(r.sort)
        .fetch_one(&mut *conn)
        .await?;
        if id != r.id && existing.is_none() {
            notes.push(moved_note(r.id, id, r.name.trim()));
        }
        id
    };
    if id != ADMINS {
        sqlx::query("DELETE FROM module_rights WHERE group_id = ?1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
        for (module, letter) in &rights {
            sqlx::query("INSERT INTO module_rights (group_id, module, letter) VALUES (?1, ?2, ?3)")
                .bind(id)
                .bind(module)
                .bind(letter)
                .execute(&mut *conn)
                .await?;
        }
    }
    Ok(Ok(existing.is_none()))
}

/// Replaces group permissions on an infoblock; groups are looked up by previous ID.
pub(super) async fn put_iblock_rights(
    conn: &mut SqliteConnection,
    r: &IblockRightsRecord,
    cache: &mut HashMap<String, i64>,
    notes: &mut Vec<String>,
) -> Put {
    let Some(iblock) = super::iblock_id(conn, &r.iblock, cache).await? else {
        return Ok(Err(format!("infoblock {} not found", r.iblock)));
    };
    if r.rights.len() > 500 || r.skipped.len() > 500 {
        return Ok(Err("the rights list is too long".into()));
    }
    for what in &r.skipped {
        notes.push(iblock_note(
            &r.iblock,
            what,
            "it is not for a group or not for the whole infoblock",
        ));
    }
    let mut rights = Vec::new();
    for (legacy, letter) in &r.rights {
        let what = format!("{legacy}:{letter}");
        let Some(legacy) = legacy.parse::<i64>().ok().filter(|_| is_letter(letter)) else {
            notes.push(iblock_note(&r.iblock, &what, "invalid record"));
            continue;
        };
        if legacy == ADMINS {
            continue;
        }
        let group: Option<i64> =
            sqlx::query_scalar("SELECT id FROM access_groups WHERE legacy_id = ?1")
                .bind(legacy)
                .fetch_optional(&mut *conn)
                .await?;
        match group {
            None => notes.push(iblock_note(&r.iblock, &what, "the group is not moved")),
            Some(EVERYONE) if letter.as_str() > EVERYONE_MAX => {
                notes.push(iblock_note(&r.iblock, &what, EVERYONE_WHY));
            }
            Some(id) => rights.push((id, letter)),
        }
    }
    sqlx::query("DELETE FROM iblock_rights WHERE iblock_id = ?1")
        .bind(iblock)
        .execute(&mut *conn)
        .await?;
    for (group, letter) in rights {
        sqlx::query("INSERT INTO iblock_rights (iblock_id, group_id, letter) VALUES (?1, ?2, ?3)")
            .bind(iblock)
            .bind(group)
            .bind(letter)
            .execute(&mut *conn)
            .await?;
    }
    Ok(Ok(false))
}
