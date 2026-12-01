#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Complex component template `news`: pages
//! `news.php`, `section.php`, `detail.php` → `<page>.html`, their phrases go to
//! one `lang/<language>.toml`, nested templates `bitrix/<component>/<template>/`
//! → `bx/<block>/<template>/`, where the block on the page finds them.

use std::path::{Path, PathBuf};

use bystrex_migrate::convert_dir;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/news/press")
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn pages_langs_and_nested_templates() {
    let tmp = tempfile::tempdir().unwrap();
    let report = convert_dir(&fixture(), tmp.path(), false).unwrap();
    let out = tmp.path();

    let news = read(out, "news.html");
    assert!(
        news.contains(
            "{{ block(\"bx:news.list\", template=\"cards\", IBLOCK_TYPE=arParams.IBLOCK_TYPE"
        ),
        "{news}"
    );
    assert!(
        news.contains("DETAIL_URL=arResult.FOLDER ~ arResult.URL_TEMPLATES.detail"),
        "{news}"
    );
    let section = read(out, "section.html");
    assert!(
        section.contains("PARENT_SECTION=arResult.VARIABLES.SECTION_ID"),
        "{section}"
    );
    // The component's return value is assigned to a variable; the block
    // is still output.
    let detail = read(out, "detail.html");
    assert!(
        detail.starts_with("{{ block(\"bx:news.detail\", IBLOCK_ID=arParams.IBLOCK_ID"),
        "{detail}"
    );
    assert!(detail.contains("{{ t(\"PRESS_BACK\") }}"), "{detail}");
    for page in [&news, &section, &detail] {
        assert!(!page.contains("MIGRATE"), "{page}");
        assert!(!page.contains("B_PROLOG"), "{page}");
    }

    // Phrases of all pages go to one file.
    let lang: toml::Table = toml::from_str(&read(out, "lang/ru.toml")).unwrap();
    assert_eq!(lang["PRESS_BACK"].as_str(), Some("To all news"));
    assert_eq!(lang["PRESS_ALL"].as_str(), Some("All news"));
    assert_eq!(read(out, "style.css"), read(&fixture(), "style.css"));

    // Nested templates go where the block looks for them.
    let cards = read(out, "bx/news.list/cards/template.html");
    assert!(cards.contains("{{ t(\"CARD_MORE\") }}"), "{cards}");
    let lang: toml::Table = toml::from_str(&read(out, "bx/news.list/cards/lang/ru.toml")).unwrap();
    assert_eq!(lang["CARD_MORE"].as_str(), Some("more"));
    assert!(out.join("bx/news.list/cards/style.css").is_file());
    assert!(out.join("bx/news.detail/.default/template.html").is_file());
    assert!(!out.join("bitrix").exists());

    // The component is not in the core and the template name is invalid: not migrated, a note is left.
    assert!(!out.join("bx/no.such").exists());
    assert!(!out.join("bx/news.list/bad name").exists());
    let notes: Vec<&str> = report.notes.iter().map(|(f, _)| f.as_str()).collect();
    assert!(
        notes.contains(&"bitrix/no.such/x/template.php"),
        "{notes:?}"
    );
    assert!(
        notes.contains(&"bitrix/news.list/bad name/template.php"),
        "{notes:?}"
    );
    assert_eq!(report.notes.len(), 2, "{:?}", report.notes);
}

/// Foreign names and links from the template folder do not write outside the destination folder.
#[cfg(unix)]
#[test]
fn hostile_names_and_links_stay_inside() {
    let src = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret").unwrap();
    let put = |rel: &str, text: &str| {
        let path = src.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    put("news.php", "<p>list</p>");
    put("lang/ru-RU!/news.php", "<?$MESS[\"X\"] = \"y\";");
    put("bitrix/news.list/%2e%2e/template.php", "<p>dots</p>");
    put("bitrix/..news.list/x/template.php", "<p>dots</p>");
    std::os::unix::fs::symlink(outside.path(), src.path().join("bitrix/news.list/link")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        src.path().join("secret.txt"),
    )
    .unwrap();

    let dst = tempfile::tempdir().unwrap();
    convert_dir(src.path(), dst.path(), false).unwrap();
    let mut files = Vec::new();
    for entry in walk(dst.path()) {
        let rel = entry
            .strip_prefix(dst.path())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(
            !std::fs::symlink_metadata(&entry).unwrap().is_symlink(),
            "{rel}"
        );
        files.push(rel);
    }
    files.sort();
    assert!(files.contains(&"news.html".to_owned()), "{files:?}");
    for bad in [
        "secret.txt",
        "bx/news.list/link",
        "lang/ru-RU!.toml",
        "%2e",
        "..",
        "bx/",
    ] {
        assert!(!files.iter().any(|f| f.contains(bad)), "{bad}: {files:?}");
    }
    assert!(!outside.path().join("news.html").exists());
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if std::fs::symlink_metadata(&path).unwrap().is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}
