//! The `code` record: a file from the previous site's `/local/`, the client's code
//! that `bystrex migrate template` migrates. The import puts a copy into the project's `legacy/`;
//! the site neither loads nor executes it.
//!
//! The path and text are untrusted input: the path is only under `/local/`, without `..`,
//! backslashes, `%`, control characters; the size is limited.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::CoreError;

/// Project folder with a copy of the previous site's code.
pub const LEGACY: &str = "legacy";
/// Limit for one file.
pub const MAX_FILE: usize = 4 * 1024 * 1024;
/// Limit for all files of one import.
pub const MAX_TOTAL: usize = 64 * 1024 * 1024;
const MAX_PATH: usize = 512;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct CodeRecord {
    /// From the previous site's root: `/local/php_interface/init.php`.
    pub path: String,
    /// Content in UTF-8.
    pub text: String,
}

/// Path parts under `/local/`, or `None` if the path is not allowed.
pub fn segments(path: &str) -> Option<Vec<&str>> {
    if path.len() > MAX_PATH {
        return None;
    }
    let rest = path.strip_prefix("/local/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let ok = parts.len() <= MAX_DEPTH
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && !p
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '\\' | '%' | ':'))
        });
    ok.then_some(parts)
}

fn invalid(path: &str, why: &str) -> CoreError {
    CoreError::Migrate(format!("code {}: {why}", path.escape_debug()))
}

/// Writes a copy of the file to `legacy/local/…`. Returns the path from the project root
/// and `true` if the file did not exist before. The copy of the previous site is not
/// edited by hand, so a repeated import overwrites it.
pub fn write(root: &Path, code: &CodeRecord) -> Result<(PathBuf, bool), CoreError> {
    let parts = segments(&code.path).ok_or_else(|| invalid(&code.path, "invalid path"))?;
    if code.text.len() > MAX_FILE {
        return Err(invalid(&code.path, "file larger than 4 MB"));
    }
    let base = root.join(LEGACY);
    let mut rel = PathBuf::from(LEGACY).join("local");
    for part in &parts {
        rel.push(part);
    }
    let target = root.join(&rel);
    let parent = target
        .parent()
        .ok_or_else(|| invalid(&code.path, "no folder"))?;
    std::fs::create_dir_all(parent).map_err(|e| invalid(&code.path, &e.to_string()))?;
    // The project folder may have been replaced by a link pointing outside: check after creating.
    let real_base = base
        .canonicalize()
        .map_err(|e| invalid(&code.path, &e.to_string()))?;
    let real_parent = parent
        .canonicalize()
        .map_err(|e| invalid(&code.path, &e.to_string()))?;
    if !real_parent.starts_with(&real_base) || target.is_symlink() {
        return Err(invalid(
            &code.path,
            "the path goes outside the legacy folder",
        ));
    }
    let created = !target.exists();
    std::fs::write(&target, &code.text).map_err(|e| invalid(&code.path, &e.to_string()))?;
    Ok((rel, created))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn only_paths_under_local() {
        assert_eq!(
            segments("/local/php_interface/init.php"),
            Some(vec!["php_interface", "init.php"])
        );
        assert!(segments(
            "/local/templates/main/components/bitrix/news.list/.default/template.php"
        )
        .is_some());
        for bad in [
            "/bitrix/php_interface/init.php",
            "local/init.php",
            "/local/../bitrix/x.php",
            "/local/a/./b.php",
            "/local/a//b.php",
            "/local/a\\..\\b.php",
            "/local/%2e%2e/b.php",
            "/local/a\0.php",
            "/local/C:/x.php",
            "/local/",
        ] {
            assert_eq!(segments(bad), None, "{bad}");
        }
    }

    #[test]
    fn writes_inside_legacy_and_refuses_symlink_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let code = CodeRecord {
            path: "/local/php_interface/init.php".into(),
            text: "<?php".into(),
        };
        let (rel, created) = write(tmp.path(), &code).unwrap();
        assert_eq!(rel, Path::new("legacy/local/php_interface/init.php"));
        assert!(created);
        assert!(!write(tmp.path(), &code).unwrap().1);
        let big = CodeRecord {
            path: "/local/big.php".into(),
            text: " ".repeat(MAX_FILE + 1),
        };
        assert!(write(tmp.path(), &big).is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), tmp.path().join("legacy/local/evil"))
                .unwrap();
            let code = CodeRecord {
                path: "/local/evil/x.php".into(),
                text: "x".into(),
            };
            assert!(write(tmp.path(), &code).is_err());
            assert!(!outside.path().join("x.php").exists());
        }
    }
}
