#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Attacks on unpacking a 1C archive: zip bomb, path escape, extra files.

use std::io::Write;
use std::path::Path;

use bystrex_1c::exchange::{unzip, UnzipLimits};
use bystrex_1c::Error;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

fn archive(dir: &Path, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
    let path = dir.join("goods.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, body) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap();
    path
}

#[test]
fn unpacks_exchange_files() {
    let tmp = tempfile::tempdir().unwrap();
    let zip = archive(
        tmp.path(),
        &[("import.xml", b"<a/>"), ("import_files/ab/1.jpg", b"jpg")],
    );
    let dest = tmp.path().join("out");
    let names = unzip(&zip, &dest, UnzipLimits::default()).unwrap();
    assert_eq!(names, ["import.xml", "import_files/ab/1.jpg"]);
    assert_eq!(
        std::fs::read(dest.join("import_files/ab/1.jpg")).unwrap(),
        b"jpg"
    );
}

#[test]
fn zip_bomb_stops_at_real_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let zeros = vec![0u8; 8 << 20];
    let zip = archive(tmp.path(), &[("import.xml", &zeros)]);
    assert!(
        std::fs::metadata(&zip).unwrap().len() < 64 << 10,
        "the archive is small, unpacked it is 8 MB"
    );
    let dest = tmp.path().join("out");
    let err = unzip(
        &zip,
        &dest,
        UnzipLimits {
            max_total: 1 << 20,
            ..UnzipLimits::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::Limit(_)), "{err}");
    assert!(
        !dest.join("import.xml").exists(),
        "the incomplete file is removed"
    );
}

#[test]
fn too_many_entries_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..20).map(|i| format!("f{i}.xml")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), b"x" as &[u8])).collect();
    let zip = archive(tmp.path(), &entries);
    let err = unzip(
        &zip,
        &tmp.path().join("out"),
        UnzipLimits {
            max_entries: 10,
            ..UnzipLimits::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::Limit(_)));
}

#[test]
fn zip_slip_and_scripts_are_refused() {
    for evil in [
        "../../evil.xml",
        "/etc/cron.d/x.xml",
        "shell.php",
        "import_files/../../../x.jpg",
        ".htaccess",
        "inner.zip",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let zip = archive(tmp.path(), &[("ok.xml", b"<a/>"), (evil, b"pwned")]);
        let dest = tmp.path().join("deep/out");
        let err = unzip(&zip, &dest, UnzipLimits::default());
        assert!(err.is_err(), "{evil}");
        assert!(!tmp.path().join("evil.xml").exists());
        assert!(!dest.join("shell.php").exists());
    }
}

#[test]
fn garbage_is_an_error_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("goods.zip");
    std::fs::write(&path, b"PK\x03\x04 not really a zip").unwrap();
    assert!(unzip(&path, &tmp.path().join("out"), UnzipLimits::default()).is_err());
}
