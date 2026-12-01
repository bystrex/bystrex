#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex restore`: refused while the server runs; after it stops, the database comes from the backup,
//! the previous one is kept, and the search index is rebuilt.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

fn bystrex(dir: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

#[test]
fn restore_needs_stopped_server() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(ok, "{out}");
    let (ok, out) = bystrex(&site, &["backup", "copy.db"]);
    assert!(ok, "{out}");

    // The server is running: restore and a second server refuse.
    let mut server = Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .args(["serve", "--bind", "127.0.0.1:0"])
        .current_dir(&site)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Keep the output pipe open, otherwise the server's next line would crash it.
    let mut output = BufReader::new(server.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert!(line.contains("http://"), "{line}");
    let (ok, out) = bystrex(&site, &["restore", "copy.db"]);
    assert!(!ok && out.contains("stop the Bystrex server"), "{out}");
    let (ok, out) = bystrex(&site, &["serve", "--bind", "127.0.0.1:0"]);
    assert!(!ok && out.contains("stop the Bystrex server"), "{out}");
    assert!(
        server.try_wait().unwrap().is_none(),
        "the server stopped by itself"
    );
    server.kill().unwrap();
    server.wait().unwrap();
    drop(output);

    let (ok, out) = bystrex(&site, &["restore", "copy.db"]);
    assert!(ok, "{out}");
    assert!(out.contains("Previous database saved"), "{out}");
    assert!(out.contains("Search index rebuilt"), "{out}");
    let saved = std::fs::read_dir(site.join("data/backup"))
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("before-restore-")
        })
        .count();
    assert_eq!(saved, 1);

    let (ok, out) = bystrex(&site, &["restore", "missing.db"]);
    assert!(!ok && out.contains("no"), "{out}");
}
