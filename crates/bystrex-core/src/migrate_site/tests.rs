use super::*;

const TOML: &str = "# my comment\n\
[server]\nbind = \"127.0.0.1:8080\"\n\n\
[site]\nid = \"s1\"\nname = \"New\"\nbase_url = \"https://new.test\"\ntemplate = \"main\"\n";

fn record(value: serde_json::Value) -> SiteRecord {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("{e}"))
}

fn sites_in(root: &Path) -> Vec<SiteConfig> {
    let text = std::fs::read_to_string(root.join("bystrex.toml")).unwrap_or_default();
    crate::config::Config::parse(&text)
        .unwrap_or_else(|e| panic!("{e}"))
        .sites
}

#[test]
fn sites_merge_into_config() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = tmp.path();
    std::fs::write(root.join("bystrex.toml"), TOML).unwrap_or_else(|e| panic!("{e}"));
    let written = write(
        root,
        vec![
            record(
                serde_json::json!({"id": "ru", "name": " Shop", "default": true, "dir": "/",
                "domains": ["Shop.example"], "sort": 1, "email": "info@shop.example", "lang": "ru",
                "date_format": "DD.MM.YYYY", "week_start": 1}),
            ),
            record(
                serde_json::json!({"id": "en", "name": "English", "dir": "/en/", "sort": 2,
                "domains": ["en.shop.example", "bad domain/x", "*.cdn.example"], "lang": "en",
                "date_format": "MM/DD/YYYY", "week_start": 0, "rtl": false}),
            ),
        ],
    );
    assert!(written.errors.is_empty(), "{:?}", written.errors);
    assert_eq!(written.sites, 2);
    let list = sites_in(root);
    assert_eq!(list.len(), 2, "{list:?}");
    let ru = &list[0];
    assert_eq!(
        (
            ru.id.as_str(),
            ru.name.as_str(),
            ru.is_default,
            ru.base_url.as_str()
        ),
        ("ru", "Shop", true, "https://new.test")
    );
    assert_eq!(
        ru.template.as_deref(),
        Some("main"),
        "the new site's template stayed"
    );
    assert_eq!(ru.domains, ["shop.example"]);
    let en = &list[1];
    assert_eq!(
        (en.site_dir.as_str(), en.base_url.as_str(), en.week_start),
        ("/en", "https://en.shop.example", Some(0))
    );
    assert_eq!(en.domains, ["en.shop.example", "*.cdn.example"]);
    let text = std::fs::read_to_string(root.join("bystrex.toml")).unwrap_or_default();
    assert!(text.starts_with("# my comment\n[server]"), "{text}");
    let notes = checklist(&written).unwrap_or_default();
    assert!(notes.contains("`s1` is now named `ru`"), "{notes}");
    assert!(notes.contains("site `en`: check address"), "{notes}");

    // A repeat does not multiply sites.
    let again = write(
        root,
        vec![record(serde_json::json!({"id": "en", "name": "EN"}))],
    );
    assert!(
        again.errors.is_empty() && again.notes.is_empty(),
        "{again:?}"
    );
    assert_eq!(sites_in(root).len(), 2);
}

#[test]
fn hostile_sites_leave_config_alone() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = tmp.path();
    std::fs::write(root.join("bystrex.toml"), TOML).unwrap_or_else(|e| panic!("{e}"));
    for bad in [
        serde_json::json!({"id": "../x", "name": "x"}),
        serde_json::json!({"id": "s2", "name": "x", "dir": "/../etc/"}),
        serde_json::json!({"id": "s1", "name": "x", "active": false}),
    ] {
        let written = write(root, vec![record(bad)]);
        assert_eq!((written.sites, written.errors.len()), (0, 1), "{written:?}");
        assert!(written.notes.is_empty());
        let text = std::fs::read_to_string(root.join("bystrex.toml")).unwrap_or_default();
        assert_eq!(text, TOML);
    }
}
