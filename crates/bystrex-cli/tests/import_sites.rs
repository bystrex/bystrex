#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Migrating sites: `site` records become `[[site]]` in
//! `bystrex.toml`, the previous system's main site takes the place of the site from
//! `bystrex init`, and the new site's address stays. Attack: a site with a traversal folder
//! is not written, the file does not change, and the import ends with an error.

use std::path::Path;
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use serde_json::{json, Value};

async fn import(dir: &Path, records: Vec<Value>, want: ExitCode) {
    let doc = json!({"manifest": {"format": 1, "source": "test"}, "records": records});
    let file = dir.with_extension("sites.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(commands::import(dir, &file, false).await.unwrap(), want);
}

#[tokio::test(flavor = "multi_thread")]
async fn sites_move_into_config() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    import(
        &dir,
        vec![
            json!({"kind": "site", "id": "ru", "name": "Shop", "default": true, "dir": "/",
                   "domains": ["shop.example"], "email": "info@shop.example", "lang": "ru"}),
            json!({"kind": "site", "id": "en", "name": "English", "dir": "/en/",
                   "lang": "en", "date_format": "MM/DD/YYYY", "week_start": 0}),
        ],
        ExitCode::SUCCESS,
    )
    .await;
    let (project, diags) = bystrex_core::Project::load_lenient(&dir);
    assert!(diags.iter().all(|d| !d.is_error()), "{diags:?}");
    let sites = &project.config.sites;
    assert_eq!(sites.len(), 2, "{sites:?}");
    assert_eq!(
        (
            sites[0].id.as_str(),
            sites[0].base_url.as_str(),
            sites[0].is_default
        ),
        ("ru", "https://site.test", true)
    );
    assert_eq!(
        (sites[1].site_dir.as_str(), sites[1].date_format()),
        ("/en", "MM/DD/YYYY")
    );
    let checklist = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(checklist.contains("## Sites"), "{checklist}");

    let before = std::fs::read_to_string(dir.join("bystrex.toml")).unwrap();
    import(
        &dir,
        vec![json!({"kind": "site", "id": "de", "name": "x", "dir": "/../../etc/"})],
        ExitCode::FAILURE,
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(dir.join("bystrex.toml")).unwrap(),
        before
    );
}
