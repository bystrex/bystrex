//! Database backups: a consistent snapshot via `VACUUM INTO`.
//! Copying the database file of a running server with WAL is unsafe; this is the only way.

use std::path::{Path, PathBuf};

use crate::{Db, DbError};

pub mod restore;
pub use restore::{restore, ServerLock};

/// Backup folder relative to the project root.
pub const DIR: &str = "data/backup";

/// A backup in the [`DIR`] folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFile {
    pub name: String,
    pub size: u64,
}

pub fn dir(root: &Path) -> PathBuf {
    root.join(DIR)
}

/// Backup name: ASCII letters, digits, `-`, `_`, `.`, the `.db` extension, no paths.
pub fn is_name(name: &str) -> bool {
    name.ends_with(".db")
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Snapshot of the database into the file `target`, which must not exist. Returns the backup size.
pub async fn snapshot(db: &Db, target: &Path) -> Result<u64, DbError> {
    if target.exists() {
        return Err(DbError::InvalidArgument(format!(
            "file {} already exists",
            target.display()
        )));
    }
    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|source| DbError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    sqlx::query("VACUUM INTO ?1")
        .bind(target.to_string_lossy().into_owned())
        .execute(db.write())
        .await?;
    std::fs::metadata(target)
        .map(|m| m.len())
        .map_err(|source| DbError::Io {
            path: target.to_path_buf(),
            source,
        })
}

/// A new backup in the [`DIR`] folder named by the current time: `bystrex-20261125-143000.db`.
pub async fn create(db: &Db, root: &Path) -> Result<BackupFile, DbError> {
    create_named(db, root, "bystrex").await
}

/// A backup in the [`DIR`] folder named `<prefix>-<time>.db`.
pub(crate) async fn create_named(
    db: &Db,
    root: &Path,
    prefix: &str,
) -> Result<BackupFile, DbError> {
    let stamp: String = sqlx::query_scalar("SELECT strftime('%Y%m%d-%H%M%S', 'now')")
        .fetch_one(db.read())
        .await?;
    let mut name = format!("{prefix}-{stamp}.db");
    let mut n = 1;
    while dir(root).join(&name).exists() {
        n += 1;
        name = format!("{prefix}-{stamp}-{n}.db");
    }
    let size = snapshot(db, &dir(root).join(&name)).await?;
    Ok(BackupFile { name, size })
}

/// Backups in the [`DIR`] folder, newest first.
pub fn list(root: &Path) -> Vec<BackupFile> {
    let mut out: Vec<BackupFile> = std::fs::read_dir(dir(root))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let meta = e.metadata().ok()?;
                    (meta.is_file() && is_name(&name)).then_some(BackupFile {
                        name,
                        size: meta.len(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}
