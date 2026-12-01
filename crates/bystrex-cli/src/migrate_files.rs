//! Export files go to `data/upload/` by the record path: `media` by ID
//! (`step=media`), `file` for files referenced from texts, by path and
//! exporter signature (`step=file`).

use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use crate::migrate_fetch::{hex, Exporter};
use crate::migrate_run::work_dir;

/// File path in `data/upload/` by the import rule: no `..` and no empty parts.
pub(crate) fn upload_path(upload: &Path, raw: &str) -> Option<PathBuf> {
    let path = raw.trim_start_matches('/');
    let path = path.strip_prefix("upload/").unwrap_or(path);
    if path.is_empty()
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return None;
    }
    if path.contains('\\') || path.contains('\0') {
        return None;
    }
    Some(upload.join(path))
}

/// No part of the path inside `data/upload/` may be a link, otherwise
/// the write would land outside the folder.
fn no_links(upload: &Path, target: &Path) -> bool {
    let Ok(rest) = target.strip_prefix(upload) else {
        return false;
    };
    let mut at = upload.to_path_buf();
    for part in rest.components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink()) {
            return false;
        }
    }
    true
}

fn sha256_file(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Some(hex(&hash.finalize()))
}

/// Where to take a record's file from.
enum Source {
    Id(i64),
    Signed { path: String, sign: String },
}

/// The file of a `media` or `file` record: name for the report, source and path; `None`
/// means the record is not about a file, `Some(Err)` a record without ID or signature.
fn source(record: &Json) -> Option<Result<(String, Source, &str), String>> {
    let raw = record
        .get("path")
        .and_then(Json::as_str)
        .unwrap_or_default();
    match record.get("kind").and_then(Json::as_str)? {
        "media" => {
            let id = record.get("id").and_then(Json::as_i64).unwrap_or(0);
            let label = format!("file {id}");
            Some(if id > 0 {
                Ok((label, Source::Id(id), raw))
            } else {
                Err(format!("{label}: invalid ID"))
            })
        }
        "file" => {
            let sign = record.get("sign").and_then(Json::as_str).unwrap_or("");
            let label = format!("file {raw:?}");
            Some(if sign.is_empty() {
                Err(format!("{label}: no exporter signature"))
            } else {
                let (path, sign) = (raw.to_owned(), sign.to_owned());
                Ok((label, Source::Signed { path, sign }, raw))
            })
        }
        _ => None,
    }
}

/// Downloads files of `media` and `file` records. A file already downloaded with the same
/// hash is not downloaded again; identical files are copied locally.
pub(crate) async fn fetch_media(
    exporter: &Exporter,
    dir: &Path,
    records: &Path,
) -> anyhow::Result<Vec<String>> {
    let upload = dir.join("data").join("upload");
    std::fs::create_dir_all(&upload)?;
    let mut problems = Vec::new();
    let mut by_hash: HashMap<String, PathBuf> = HashMap::new();
    let (mut fetched, mut kept) = (0usize, 0usize);
    let reader = std::io::BufReader::new(std::fs::File::open(records)?);
    for line in reader.lines() {
        let record: Json = match serde_json::from_str(&line?) {
            Ok(record) => record,
            Err(_) => continue,
        };
        let (label, from, raw) = match source(&record) {
            None => continue,
            Some(Err(why)) => {
                problems.push(why);
                continue;
            }
            Some(Ok(found)) => found,
        };
        let want = record
            .get("sha256")
            .and_then(Json::as_str)
            .map(str::to_ascii_lowercase);
        let Some(target) = upload_path(&upload, raw) else {
            problems.push(format!("{label}: invalid path {raw:?}"));
            continue;
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if !no_links(&upload, &target) {
            problems.push(format!("{label}: path {raw:?} goes through a link"));
            continue;
        }
        let existing = target.is_file().then(|| sha256_file(&target)).flatten();
        if let Some(have) = &existing {
            if want.as_ref().is_none_or(|w| w == have) {
                by_hash.insert(have.clone(), target);
                kept += 1;
                continue;
            }
        }
        // A partially downloaded file stays outside data/upload/: the site does not serve it.
        let part = work_dir(dir).join("media.part");
        let got = match (want.as_ref().and_then(|w| by_hash.get(w)), &from) {
            (Some(copy), _) => std::fs::copy(copy, &part)
                .map(|_| want.clone().unwrap_or_default())
                .map_err(anyhow::Error::from),
            (None, Source::Id(id)) => exporter.media(*id, &part).await.map(|(_, h)| h),
            (None, Source::Signed { path, sign }) => {
                exporter.file(path, sign, &part).await.map(|(_, h)| h)
            }
        };
        match got {
            Ok(hash) if want.as_ref().is_none_or(|w| *w == hash) => {
                std::fs::rename(&part, &target)?;
                by_hash.insert(hash, target);
                fetched += 1;
            }
            Ok(hash) => {
                std::fs::remove_file(&part).ok();
                problems.push(format!("{label}: SHA-256 {hash} does not match the export"));
            }
            Err(error) => {
                std::fs::remove_file(&part).ok();
                problems.push(format!("{label}: {error:#}"));
            }
        }
    }
    println!("  files downloaded: {fetched}, already present: {kept}");
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_paths_stay_inside() {
        let up = Path::new("/s/data/upload");
        assert_eq!(
            upload_path(up, "/upload/iblock/a1/x.jpg"),
            Some(up.join("iblock/a1/x.jpg"))
        );
        for bad in [
            "",
            "/upload/",
            "../x",
            "a/../../x",
            "a//b",
            "a\\..\\b",
            "./a",
        ] {
            assert_eq!(upload_path(up, bad), None, "{bad}");
        }
    }

    #[test]
    fn file_records_need_id_or_signature() {
        let media = serde_json::json!({"kind": "media", "id": 0, "path": "a.jpg"});
        assert!(matches!(source(&media), Some(Err(_))));
        let file = serde_json::json!({"kind": "file", "path": "medialibrary/a.jpg"});
        assert!(matches!(source(&file), Some(Err(_))));
        let signed = serde_json::json!({"kind": "file", "path": "a.jpg", "sign": "ab"});
        assert!(matches!(
            source(&signed),
            Some(Ok((_, Source::Signed { .. }, "a.jpg")))
        ));
        assert!(source(&serde_json::json!({"kind": "page"})).is_none());
    }
}
