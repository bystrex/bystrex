//! Product images and files from the exchange folder into the media library.
//!
//! The converter yields file links as it parses; they are written line by line
//! to a temporary file and processed in batches after the products are imported.
//! The first image becomes the preview and detail image, the rest go to the
//! `MORE_PHOTO` property, files go to the `FILES` property.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use bystrex_1c::convert::FileRef;
use bystrex_core::media::MAX_SIZE;
use bystrex_db::catalog::exchange::{attach_files, ProductFiles};
use bystrex_db::media::{self, Upload};
use bystrex_db::{Db, DbError};
use bystrex_web::AppState;

use crate::auth;
use crate::error::AdminError;

/// How many products are updated in one transaction.
const BATCH: usize = 200;

/// Temporary links file of one import. Deleted on drop.
pub(super) struct Spool {
    path: PathBuf,
    out: Option<BufWriter<File>>,
}

impl Spool {
    pub(super) fn new(root: &Path) -> Result<Self, AdminError> {
        let dir = root.join("data");
        std::fs::create_dir_all(&dir).map_err(|e| AdminError::Internal(e.to_string()))?;
        let path = dir.join(format!("1c_files_{}.ndjson", auth::random_hex(8)?));
        let out = File::create(&path).map_err(|e| AdminError::Internal(e.to_string()))?;
        Ok(Self {
            path,
            out: Some(BufWriter::new(out)),
        })
    }

    /// Writes one link. A disk error disables files for this import,
    /// but not the product import itself.
    pub(super) fn push(&mut self, file: &FileRef) {
        let Some(out) = &mut self.out else { return };
        let line = serde_json::to_string(file).unwrap_or_default();
        if out
            .write_all(line.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .is_err()
        {
            tracing::warn!("1C exchange: could not write the product file list");
            self.out = None;
        }
    }

    fn finish(&mut self) -> Option<&Path> {
        let mut out = self.out.take()?;
        out.flush().ok()?;
        Some(&self.path)
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A file from the exchange folder, if it is a real file, lies inside the folder and is no larger
/// than the media library limit. The path has already passed `safe_path`; here the path
/// after resolving links is checked: a symbolic link from an archive or on disk
/// cannot lead outside the folder.
async fn load(dir: &Path, rel: &str) -> Option<Vec<u8>> {
    let real = tokio::fs::canonicalize(dir.join(rel)).await.ok()?;
    if !real.starts_with(dir) {
        tracing::warn!(path = rel, "1C exchange: file outside the exchange folder");
        return None;
    }
    let meta = tokio::fs::metadata(&real).await.ok()?;
    if !meta.is_file() || meta.len() > MAX_SIZE as u64 {
        return None;
    }
    tokio::fs::read(&real).await.ok()
}

/// A file into the media library: `(id, address)`. Invalid content
/// (a non-image posing as an image, a forbidden type) is skipped.
async fn store(
    db: &Db,
    upload_dir: &Path,
    dir: &Path,
    rel: &str,
) -> Result<Option<(i64, String)>, DbError> {
    let Some(data) = load(dir, rel).await else {
        return Ok(None);
    };
    let upload = Upload {
        filename: rel,
        data: &data,
        collection_id: None,
        description: "",
        user_id: None,
    };
    match media::add(db, upload_dir, &upload).await {
        Ok((id, _)) => Ok(media::get(db, id).await?.map(|item| (id, item.url()))),
        Err(DbError::InvalidArgument(why)) => {
            tracing::warn!(path = rel, "1C exchange: file skipped: {why}");
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Links files from `spool` to products. Returns the number of products with files.
pub(super) async fn attach(
    app: &AppState,
    dir: &Path,
    spool: &mut Spool,
) -> Result<usize, AdminError> {
    let Some(path) = spool.finish() else {
        return Ok(0);
    };
    let Ok(dir) = tokio::fs::canonicalize(dir).await else {
        return Ok(0);
    };
    let upload_dir = app.site().await.project.upload_dir();
    let db = app.db();
    let reader = BufReader::new(File::open(path).map_err(|e| AdminError::Internal(e.to_string()))?);
    let (mut batch, mut total) = (Vec::new(), 0);
    for line in reader.lines() {
        let line = line.map_err(|e| AdminError::Internal(e.to_string()))?;
        let Ok(file) = serde_json::from_str::<FileRef>(&line) else {
            continue;
        };
        let mut update = ProductFiles {
            iblock: file.iblock,
            xml_id: file.xml_id,
            ..ProductFiles::default()
        };
        for rel in &file.pictures {
            match store(db, &upload_dir, &dir, rel).await? {
                Some((id, _)) if update.picture.is_none() => update.picture = Some(id),
                Some((_, url)) => update.more_photo.push(url),
                None => {}
            }
        }
        for rel in &file.files {
            if let Some((_, url)) = store(db, &upload_dir, &dir, rel).await? {
                update.files.push(url);
            }
        }
        batch.push(update);
        total += 1;
        if batch.len() >= BATCH {
            attach_files(db, &batch).await?;
            batch.clear();
        }
    }
    if !batch.is_empty() {
        attach_files(db, &batch).await?;
    }
    Ok(total)
}
