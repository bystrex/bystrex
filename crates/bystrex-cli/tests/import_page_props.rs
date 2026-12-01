#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Page and folder properties on migration:
//! `SetPageProperty` from the page PHP and the record's `properties` → front matter,
//! a `folder` record (`.section.php`) → `pages/<folder>/_section.toml`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_web::probe::probe;
use bystrex_web::Mode;
use serde_json::{json, Value};

async fn import(dir: &Path, records: Vec<Value>, want: ExitCode) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    doc["records"].as_array_mut().unwrap().extend(records);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(commands::import(dir, &file, false).await.unwrap(), want);
}

#[tokio::test(flavor = "multi_thread")]
async fn page_and_folder_properties_move() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    let php = "<?require($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/header.php\");\n\
               $APPLICATION->SetTitle(\"Delivery\");\n\
               $APPLICATION->SetPageProperty(\"keywords\", \"delivery, terms\");\n\
               $APPLICATION->SetPageProperty(\"robots\", \"noindex\");?>\n\
               <p>Fast delivery</p>\n\
               <?require($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/footer.php\");?>";
    import(
        &dir,
        vec![
            json!({"kind": "page", "path": "/help/delivery/", "php": php,
                   "properties": {"robots": "index, follow", "Show_Banner": "Y"}}),
            json!({"kind": "folder", "path": "/", "properties": {"keywords": "shop"}}),
            json!({"kind": "folder", "path": "/help/", "name": "Customer\nhelp",
                   "properties": {"KEYWORDS": "help", "description": "Answers"}}),
            // Untrusted input: escaping the folder, an address without `/`, a malformed property name.
            json!({"kind": "folder", "path": "/../outside/", "name": "x"}),
            json!({"kind": "folder", "path": "/help", "name": "x"}),
            json!({"kind": "folder", "path": "/odd/", "properties": {"a b": "x"}}),
        ],
        ExitCode::FAILURE,
    )
    .await;

    let page = std::fs::read_to_string(dir.join("pages/help/delivery.html")).unwrap();
    // The record value takes precedence over the one found in the page code.
    assert!(page.contains("robots: index, follow\n"), "{page}");
    assert!(page.contains("keywords: delivery, terms\n"), "{page}");
    assert!(page.contains("property.show_banner: Y\n"), "{page}");
    let section = std::fs::read_to_string(dir.join("pages/help/_section.toml")).unwrap();
    assert!(section.contains("name = \"Customer help\""), "{section}");
    assert!(section.contains("keywords = \"help\""), "{section}");
    assert!(dir.join("pages/_section.toml").is_file());
    assert!(!dir.join("outside").exists() && !tmp.path().join("outside").exists());
    assert!(!dir.join("pages/odd").exists());
    assert!(!dir.join("pages/help/x").exists());

    // A repeated import does not overwrite edits.
    std::fs::write(
        dir.join("pages/help/_section.toml"),
        "name = \"Own\"\n[properties]\ndescription = \"Answers\"\n",
    )
    .unwrap();
    import(
        &dir,
        vec![json!({"kind": "folder", "path": "/help/", "name": "Help"})],
        ExitCode::SUCCESS,
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(dir.join("pages/help/_section.toml")).unwrap(),
        "name = \"Own\"\n[properties]\ndescription = \"Answers\"\n"
    );

    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();
    let reply = probe(&state, "/help/delivery/").await.unwrap();
    assert_eq!(reply.status, 200, "{}", reply.body);
    for part in [
        "<meta name=\"keywords\" content=\"delivery, terms\">",
        "<meta name=\"description\" content=\"Answers\">",
        "href=\"/help/\">Own</a>",
        "Fast delivery",
    ] {
        assert!(reply.body.contains(part), "{part}\n{}", reply.body);
    }
}
