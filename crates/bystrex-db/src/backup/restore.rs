//! Restoring the database from a backup (`bystrex restore`). Only with the server
//! stopped: the server holds the `<db>.lock` lock, and restore takes the same one.
//! Before replacement the current database is saved to `data/backup/`, the backup is checked
//! (`integrity_check`, schema version), and the file is swapped by renaming, so the database
//! is never left half-written.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use super::{create_named, BackupFile};
use crate::{migrations, Db, DbError};

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> DbError + '_ {
    move |source| DbError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn sibling(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The database lock held by a running server. Released when the value is dropped
/// or the process exits (including a crash).
#[derive(Debug)]
pub struct ServerLock {
    _file: File,
}

impl ServerLock {
    /// Takes the `<db>.lock` lock; if it is taken, the server is already running.
    pub fn acquire(db_path: &Path) -> Result<Self, DbError> {
        let path = sibling(db_path, ".lock");
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(io(dir))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(DbError::InvalidArgument(format!(
                "database {} is in use: stop the Bystrex server",
                db_path.display()
            ))),
            Err(TryLockError::Error(e)) => Err(io(&path)(e)),
        }
    }
}

/// What the restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// A backup of the database as it was before the restore (in `data/backup/`).
    pub previous: Option<BackupFile>,
    /// Schema version of the restored backup before migrations.
    pub version: i64,
}

/// Checks a backup: intact, a Bystrex database, schema not newer than this build.
async fn check(source: &Path) -> Result<i64, DbError> {
    if !source.is_file() {
        return Err(DbError::InvalidArgument(format!(
            "no file {}",
            source.display()
        )));
    }
    let db = Db::open_read_only(source).await?;
    let result = async {
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(db.read())
            .await?;
        if integrity != "ok" {
            return Err(DbError::InvalidArgument(format!(
                "the backup is corrupted: {integrity}"
            )));
        }
        let version: Option<i64> = sqlx::query_scalar("SELECT MAX(version) FROM schema_migrations")
            .fetch_one(db.read())
            .await
            .map_err(|_| DbError::InvalidArgument("this is not a Bystrex database backup".to_owned()))?;
        let version = version.unwrap_or(0);
        if version > migrations::latest() {
            return Err(DbError::InvalidArgument(format!(
                "the backup was made by a newer Bystrex version (schema {version}, this build knows {})",
                migrations::latest()
            )));
        }
        Ok(version)
    }
    .await;
    db.close().await;
    result
}

/// Restores the database `db_path` of the project `root` from the file `source`.
pub async fn restore(root: &Path, db_path: &Path, source: &Path) -> Result<Restored, DbError> {
    let _lock = ServerLock::acquire(db_path)?;
    let version = check(source).await?;

    let previous = if db_path.is_file() {
        let db = Db::open(db_path).await?;
        let saved = create_named(&db, root, "before-restore").await;
        db.close().await;
        Some(saved?)
    } else {
        None
    };

    let temp = sibling(db_path, ".restore");
    std::fs::copy(source, &temp).map_err(io(&temp))?;
    for suffix in ["-wal", "-shm"] {
        let path = sibling(db_path, suffix);
        if path.exists() {
            std::fs::remove_file(&path).map_err(io(&path))?;
        }
    }
    std::fs::rename(&temp, db_path).map_err(io(db_path))?;

    // A backup older than the build catches up with the schema through migrations.
    let db = Db::open(db_path).await?;
    db.close().await;
    Ok(Restored { previous, version })
}
