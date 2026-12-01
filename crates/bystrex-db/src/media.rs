//! Media library: files in `data/upload/medialibrary/` and their descriptions in the database.
//! Identical content is stored once: a repeated upload returns
//! the existing file. Collections form a tree; a file is in one collection
//! or outside collections.

use std::path::{Path, PathBuf};

use bystrex_core::media::{self, check};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Sqlite};

use crate::error::DbError;
use crate::pool::Db;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Item {
    pub id: i64,
    pub collection_id: Option<i64>,
    pub name: String,
    /// Path from `data/upload/`: `medialibrary/3fa/9c1e2d7a-office.jpg`.
    pub path: String,
    pub sha256: String,
    pub size: i64,
    pub mime: String,
    pub kind: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub description: String,
    pub keywords: String,
    pub user_id: Option<i64>,
    pub created_at: String,
}

impl Item {
    /// File address on the site.
    pub fn url(&self) -> String {
        format!("/upload/{}", self.path)
    }
}

const ITEM: &str = "id, collection_id, name, path, sha256, size, mime, kind, width, height, \
                    description, keywords, user_id, created_at";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct Collection {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub description: String,
    pub sort: i64,
}

#[derive(Debug, Clone, Default)]
pub struct CollectionInput {
    pub parent_id: Option<i64>,
    pub name: String,
    pub description: String,
    pub sort: i64,
}

/// A new file.
pub struct Upload<'a> {
    pub filename: &'a str,
    pub data: &'a [u8],
    pub collection_id: Option<i64>,
    pub description: &'a str,
    pub user_id: Option<i64>,
}

/// File fields that change in the form.
#[derive(Debug, Clone, Default)]
pub struct ItemInput {
    pub name: String,
    pub collection_id: Option<i64>,
    pub description: String,
    pub keywords: String,
}

/// File query: collection (`Some(None)` means outside collections), kind, substring.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub collection: Option<Option<i64>>,
    pub kind: Option<String>,
    pub search: String,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> DbError + '_ {
    move |source| DbError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Saves a file. `Ok((id, false))` is a new one, `(id, true)` means the file already existed.
pub async fn add(db: &Db, upload_dir: &Path, upload: &Upload<'_>) -> Result<(i64, bool), DbError> {
    let checked = check(upload.filename, upload.data).map_err(DbError::InvalidArgument)?;
    let sha = hex(&Sha256::digest(upload.data));
    let same: Option<i64> =
        sqlx::query_scalar("SELECT id FROM media_items WHERE sha256 = ?1 LIMIT 1")
            .bind(&sha)
            .fetch_optional(db.read())
            .await?;
    if let Some(id) = same {
        return Ok((id, true));
    }
    let rel = format!(
        "{}/{}/{}-{}",
        media::DIR,
        &sha[..3],
        &sha[3..11],
        media::disk_name(upload.filename, checked.ext)
    );
    let target = upload_dir.join(&rel);
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(io(parent))?;
    }
    let partial = target.with_extension("part");
    tokio::fs::write(&partial, upload.data)
        .await
        .map_err(io(&partial))?;
    tokio::fs::rename(&partial, &target)
        .await
        .map_err(io(&target))?;
    let name = upload
        .filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let (width, height) = checked.size.map_or((None, None), |(w, h)| {
        (Some(i64::from(w)), Some(i64::from(h)))
    });
    let id = sqlx::query_scalar(
        "INSERT INTO media_items (collection_id, name, path, sha256, size, mime, kind, width, height,
                                  description, user_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
    )
    .bind(upload.collection_id)
    .bind(name)
    .bind(&rel)
    .bind(&sha)
    .bind(i64::try_from(upload.data.len()).unwrap_or(i64::MAX))
    .bind(checked.mime)
    .bind(checked.kind.as_str())
    .bind(width)
    .bind(height)
    .bind(upload.description.trim())
    .bind(upload.user_id)
    .fetch_one(db.write())
    .await?;
    Ok((id, false))
}

const WHERE: &str = "WHERE (?1 = 0 OR collection_id IS ?2) AND (?3 IS NULL OR kind = ?3) \
                     AND (?4 = '' OR name LIKE '%' || ?4 || '%' OR description LIKE '%' || ?4 || '%' \
                          OR keywords LIKE '%' || ?4 || '%')";

pub async fn list(db: &Db, q: &Query, limit: u32, offset: u32) -> Result<Vec<Item>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Item>(sqlx::AssertSqlSafe(format!(
        "SELECT {ITEM} FROM media_items {WHERE} ORDER BY id DESC LIMIT ?5 OFFSET ?6"
    )))
    .bind(q.collection.is_some())
    .bind(q.collection.flatten())
    .bind(q.kind.as_deref())
    .bind(q.search.trim())
    .bind(limit)
    .bind(offset)
    .fetch_all(db.read())
    .await?)
}

pub async fn count(db: &Db, q: &Query) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM media_items {WHERE}"
    )))
    .bind(q.collection.is_some())
    .bind(q.collection.flatten())
    .bind(q.kind.as_deref())
    .bind(q.search.trim())
    .fetch_one(db.read())
    .await?)
}

pub async fn get(db: &Db, id: i64) -> Result<Option<Item>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Item>(sqlx::AssertSqlSafe(format!(
        "SELECT {ITEM} FROM media_items WHERE id = ?1"
    )))
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// A file by its path inside the uploads folder (`iblock/3a1/promo.jpg`).
pub async fn by_path(db: &Db, path: &str) -> Result<Option<Item>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Item>(sqlx::AssertSqlSafe(format!(
        "SELECT {ITEM} FROM media_items WHERE path = ?1"
    )))
    .bind(path)
    .fetch_optional(db.read())
    .await?)
}

pub async fn update(db: &Db, id: i64, input: &ItemInput) -> Result<bool, DbError> {
    if input.name.trim().is_empty() {
        return Err(DbError::InvalidArgument(
            "The name is not filled in.".into(),
        ));
    }
    let done = sqlx::query(
        "UPDATE media_items SET name = ?2, collection_id = ?3, description = ?4, keywords = ?5
         WHERE id = ?1",
    )
    .bind(id)
    .bind(input.name.trim())
    .bind(input.collection_id)
    .bind(input.description.trim())
    .bind(input.keywords.trim())
    .execute(db.write())
    .await?;
    Ok(done.rows_affected() > 0)
}

/// Deletes a file from the library and from disk.
pub async fn delete(db: &Db, upload_dir: &Path, id: i64) -> Result<Option<Item>, DbError> {
    let Some(item) = get(db, id).await? else {
        return Ok(None);
    };
    sqlx::query("DELETE FROM media_items WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    let file: PathBuf = upload_dir.join(&item.path);
    match tokio::fs::remove_file(&file).await {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&file)(e)),
    }
    Ok(Some(item))
}

/// Collections as a tree: parent before children; the second value is the depth from 0.
pub async fn collections(db: &Db) -> Result<Vec<(Collection, usize)>, DbError> {
    let all = sqlx::query_as::<Sqlite, Collection>(
        "SELECT id, parent_id, name, description, sort FROM media_collections ORDER BY sort, name, id",
    )
    .fetch_all(db.read())
    .await?;
    fn walk(
        all: &[Collection],
        parent: Option<i64>,
        depth: usize,
        out: &mut Vec<(Collection, usize)>,
    ) {
        for c in all.iter().filter(|c| c.parent_id == parent) {
            out.push((c.clone(), depth));
            if depth < 32 {
                walk(all, Some(c.id), depth + 1, out);
            }
        }
    }
    let mut out = Vec::with_capacity(all.len());
    walk(&all, None, 0, &mut out);
    Ok(out)
}

pub async fn collection(db: &Db, id: i64) -> Result<Option<Collection>, DbError> {
    Ok(sqlx::query_as::<Sqlite, Collection>(
        "SELECT id, parent_id, name, description, sort FROM media_collections WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(db.read())
    .await?)
}

/// Creates or changes a collection; its parent cannot be inside it.
pub async fn save_collection(
    db: &Db,
    id: Option<i64>,
    input: &CollectionInput,
) -> Result<i64, DbError> {
    if input.name.trim().is_empty() {
        return Err(DbError::InvalidArgument(
            "The collection name is not filled in.".into(),
        ));
    }
    if let (Some(id), Some(parent)) = (id, input.parent_id) {
        let tree = collections(db).await?;
        let mut cursor = Some(parent);
        while let Some(at) = cursor {
            if at == id {
                return Err(DbError::InvalidArgument(
                    "A collection cannot be nested in itself.".into(),
                ));
            }
            cursor = tree
                .iter()
                .find(|(c, _)| c.id == at)
                .and_then(|(c, _)| c.parent_id);
        }
    }
    let saved = sqlx::query_scalar(
        "INSERT INTO media_collections (id, parent_id, name, description, sort)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET parent_id = ?2, name = ?3, description = ?4, sort = ?5
         RETURNING id",
    )
    .bind(id)
    .bind(input.parent_id)
    .bind(input.name.trim())
    .bind(input.description.trim())
    .bind(input.sort)
    .fetch_one(db.write())
    .await?;
    Ok(saved)
}

/// Deletes a collection and nested ones; files end up outside collections.
pub async fn delete_collection(db: &Db, id: i64) -> Result<bool, DbError> {
    let done = sqlx::query("DELETE FROM media_collections WHERE id = ?1")
        .bind(id)
        .execute(db.write())
        .await?;
    Ok(done.rows_affected() > 0)
}
