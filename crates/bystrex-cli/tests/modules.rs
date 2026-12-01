#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex module`: installing, updating, listing, removing and creating a module skeleton.

use std::path::{Path, PathBuf};
use std::process::Command;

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

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/modules/acme.hello")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn add_update_list_remove() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(ok, "{out}");
    let source = fixture();
    let source = source.to_str().unwrap();

    let (ok, out) = bystrex(&site, &["module", "add", source]);
    assert!(ok, "{out}");
    assert!(site
        .join("local/modules/acme.hello/install/module.toml")
        .is_file());
    let lock = std::fs::read_to_string(site.join("modules.lock")).unwrap();
    assert!(
        lock.contains("id = \"acme.hello\"") && lock.contains("version = \"1.0.0\""),
        "{lock}"
    );
    let (ok, out) = bystrex(&site, &["check"]);
    assert!(ok, "{out}");

    // A repeated install and an update to the same version are refused.
    let (ok, out) = bystrex(&site, &["module", "add", source]);
    assert!(!ok && out.contains("already installed"), "{out}");
    let (ok, out) = bystrex(&site, &["module", "update", source]);
    assert!(!ok && out.contains("not newer"), "{out}");

    // An edit of a file on the server shows in the list.
    let (_, out) = bystrex(&site, &["module", "list"]);
    assert!(
        out.contains("acme.hello  1.0.0") && out.contains("as installed"),
        "{out}"
    );
    std::fs::write(
        site.join("local/modules/acme.hello/lib/extra.js"),
        "// edit\n",
    )
    .unwrap();
    let (_, out) = bystrex(&site, &["module", "list", "--json"]);
    assert!(out.contains("changed after installation"), "{out}");

    // A new version installs; the edit is replaced with the package files.
    let newer = tmp.path().join("newer");
    copy_dir(&fixture(), &newer);
    let manifest = newer.join("install/module.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace("version = \"1.0.0\"", "version = \"1.1.0\""),
    )
    .unwrap();
    let (ok, out) = bystrex(&site, &["module", "update", newer.to_str().unwrap()]);
    assert!(ok, "{out}");
    assert!(!site.join("local/modules/acme.hello/lib/extra.js").exists());
    let (_, out) = bystrex(&site, &["module", "list"]);
    assert!(
        out.contains("1.1.0") && out.contains("as installed"),
        "{out}"
    );

    // A broken module does not install; the previous version stays.
    let broken = tmp.path().join("broken");
    copy_dir(&newer, &broken);
    let text = std::fs::read_to_string(broken.join("install/module.toml")).unwrap();
    std::fs::write(
        broken.join("install/module.toml"),
        text.replace("version = \"1.1.0\"", "version = \"2.0.0\"")
            .replace("bystrex = \">=0.0.1\"", "bystrex = \">=99.0\""),
    )
    .unwrap();
    let (ok, out) = bystrex(&site, &["module", "update", broken.to_str().unwrap()]);
    assert!(!ok && out.contains("requires core"), "{out}");
    let (_, out) = bystrex(&site, &["module", "list"]);
    assert!(out.contains("1.1.0"), "{out}");

    let (ok, out) = bystrex(&site, &["module", "remove", "acme.hello"]);
    assert!(ok, "{out}");
    assert!(!site.join("local/modules/acme.hello").exists());
    let lock = std::fs::read_to_string(site.join("modules.lock")).unwrap();
    assert!(!lock.contains("acme.hello"));
}

#[test]
fn new_module_passes_check() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tmp.path().join("site");
    let (ok, out) = bystrex(tmp.path(), &["init", "site"]);
    assert!(ok, "{out}");
    let (ok, out) = bystrex(
        &site,
        &["module", "new", "acme.calc", "--name", "Calculator"],
    );
    assert!(ok, "{out}");
    for file in [
        "install/module.toml",
        "include.js",
        "options.toml",
        "admin/menu.toml",
        "admin/main.js",
    ] {
        assert!(
            site.join("local/modules/acme.calc").join(file).is_file(),
            "{file}"
        );
    }
    let (ok, out) = bystrex(&site, &["check"]);
    assert!(ok, "{out}");
    let (ok, out) = bystrex(&site, &["module", "new", "Bad-Id"]);
    assert!(!ok && out.contains("vendor.module"), "{out}");
}
