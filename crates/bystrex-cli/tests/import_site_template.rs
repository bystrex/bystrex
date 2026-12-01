#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The previous site's site template from `code` records:
//! `header.php` + `footer.php` → `local/templates/<template>/layout.html`;
//! a template without a condition becomes the main one, pages open in it, and the menu
//! uses the Bitrix component template from the same site template.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_core::config::Config;
use bystrex_web::probe::probe;
use bystrex_web::Mode;
use serde_json::{json, Value};

fn fixture_doc() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `code` records for all files of the `fixtures/legacy/site` folder in the template `name`.
fn site_code(name: &str) -> Vec<Value> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/site");
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path.strip_prefix(&root).unwrap().to_str().unwrap();
            out.push(json!({
                "kind": "code",
                "path": format!("/local/templates/{name}/{rel}"),
                "text": std::fs::read_to_string(&path).unwrap(),
            }));
        }
    }
    out
}

async fn import(dir: &Path, records: Vec<Value>) {
    let mut doc = fixture_doc();
    doc["records"].as_array_mut().unwrap().extend(records);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(
        commands::import(dir, &file, false).await.unwrap(),
        ExitCode::SUCCESS
    );
}

fn site(tmp: &Path) -> PathBuf {
    let dir = tmp.join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    // The old site's language is `ru`: its templates keep phrases in `lang/ru/`.
    let config = std::fs::read_to_string(dir.join("bystrex.toml")).unwrap();
    std::fs::write(
        dir.join("bystrex.toml"),
        config.replacen("lang = \"en\"", "lang = \"ru\"", 1),
    )
    .unwrap();
    std::fs::write(
        dir.join("menu/top.toml"),
        "[[item]]\ntitle = \"Home\"\nurl = \"/\"\n\n[[item]]\ntitle = \"Promotions\"\nurl = \"/promo/\"\n\n[[item]]\ntitle = \"Hidden\"\nurl = \"/hidden/\"\n",
    )
    .unwrap();
    dir
}

fn page() -> Value {
    json!({"kind": "page", "path": "/promo/", "title": "Promotion", "html": "<p>Discounts</p>"})
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_site_template_serves_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = site(tmp.path());
    let mut records = site_code("corp");
    records.push(page());
    records.push(json!({"kind": "page", "path": "/", "title": "Home", "html": "<p>House</p>"}));
    records.push(
        json!({"kind": "area", "path": "/include/copyright.php", "php": "&copy; Example Company"}),
    );
    // The shared `.default` folder: `IncludeFile` looks there if the site template has no such file.
    records.push(
        json!({"kind": "code", "path": "/local/templates/.default/include_areas/socials.php",
        "text": "<p class=\"socials\"><?=\"Follow us\"?></p>"}),
    );
    records.push(
        json!({"kind": "code", "path": "/local/templates/.default/include_areas/bad name.php",
        "text": "<p>bad</p>"}),
    );
    records.push(json!({"kind": "audit", "assignments": [
        {"template": "corp", "condition": "", "sort": 1}
    ]}));
    import(&dir, records).await;

    let corp = dir.join("local/templates/corp");
    assert!(corp.join("layout.html").is_file());
    assert!(corp.join("lang/ru.toml").is_file());
    assert!(corp.join("components/bx/menu/top/template.html").is_file());
    assert!(corp.join("include_areas/phone.html").is_file());
    let shared = dir.join("local/templates/.default/include_areas");
    assert!(shared.join("socials.html").is_file());
    assert!(!shared.join("bad name.html").exists());
    assert!(!corp.join("include_areas/socials.html").exists());
    // What the previous template lacked comes from the main one: page, 404, search.
    for file in ["page.html", "404.html", "search.html"] {
        assert!(corp.join(file).is_file(), "{file}");
    }
    let config =
        Config::parse(&std::fs::read_to_string(dir.join("bystrex.toml")).unwrap()).unwrap();
    assert_eq!(config.site().template(), "corp");
    let migration = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    for part in [
        "## Site template corp",
        "bitrix:sale.basket.basket.line",
        "- [ ] `page.html`",
        "the main site template",
    ] {
        assert!(migration.contains(part), "{part}\n{migration}");
    }

    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();
    let promo = probe(&state, "/promo/").await.unwrap();
    assert_eq!(promo.status, 200, "{}", promo.body);
    let body = &promo.body;
    for part in [
        "<title>Promotion</title>",
        "href=\"/local/templates/corp/template_styles.css\"",
        "href=\"/local/templates/corp/css/print.css\"",
        "alt=\"To the home page\"",
        "<ul class=\"top-menu\">",
        "<li class=\"selected\"><a href=\"/promo/\">Promotions</a></li>",
        "<li><a href=\"/\">Home</a></li>",
        "<h1 class=\"page-title\">Promotion</h1>",
        "<p>Discounts</p>",
        "Made to test the migration",
        "&copy; Example Company",
        // An area from the template folder: `SITE_TEMPLATE_PATH."/include_areas/phone.php"`.
        "<a class=\"phone\" href=\"tel:+70000000000\">",
        "<address>1 Example St.</address>",
        "<p class=\"socials\">Follow us</p>",
        "<meta charset=\"UTF-8\">",
        "<p class=\"promo-banner\">Deals of the week</p>",
    ] {
        assert!(body.contains(part), "{part}\n{body}");
    }
    assert!(!body.contains("MIGRATE"), "{body}");
    // The menu template's `SetViewTarget` goes into the header's `ShowViewContent`, above the menu itself.
    // The menu template's `continue`: the item is skipped but is still in `arResult`.
    assert!(!body.contains("/hidden/"), "{body}");
    let side = body.find("<p class=\"side-menu\">Menu items: 3</p>");
    let aside = body.find("<aside class=\"side\">");
    let menu = body.find("<ul class=\"top-menu\">");
    assert!(aside < side && side < menu && aside.is_some(), "{body}");
    assert!(!body.contains("<?"), "{body}");
    // Home page by `GetCurPage(true) == SITE_DIR."index.php"`, as in Bitrix.
    assert!(!body.contains("home-promo"), "{body}");
    assert!(body.contains("inner-page"), "{body}");
    let home = probe(&state, "/").await.unwrap();
    assert_eq!(home.status, 200, "{}", home.body);
    assert!(home.body.contains("home-promo"), "{}", home.body);
    assert!(!home.body.contains("inner-page"), "{}", home.body);
    // `CSite::InDir('/promo/')`: only in the promotions folder.
    assert!(!home.body.contains("promo-banner"), "{}", home.body);
    // `date("Y")` and the site name from `COption::GetOptionString("main", "site_name")`.
    let year = home
        .body
        .split("<p class=\"copy\">&copy; ")
        .nth(1)
        .unwrap_or_default();
    assert!(
        year.starts_with("20") && year[4..].starts_with(" Site</p>"),
        "{}",
        home.body
    );
    let missing = probe(&state, "/nope/").await.unwrap();
    assert_eq!(missing.status, 404);
    assert!(
        missing.body.contains("<ul class=\"top-menu\">"),
        "{}",
        missing.body
    );
}

/// A template with the main template's name: untouched skeleton files are replaced, edited
/// ones stay. Attacks: `.default` does not become a site template; a name with a
/// newline and escaping the folder are not migrated.
#[tokio::test(flavor = "multi_thread")]
async fn edited_files_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = site(tmp.path());
    let main = dir.join("local/templates/main");
    let page_html = std::fs::read_to_string(main.join("page.html")).unwrap();
    std::fs::write(
        main.join("layout.html"),
        "{% block content %}{% endblock %}<!-- own -->",
    )
    .unwrap();
    let mut records = site_code("main");
    records.extend(site_code(".default"));
    records.push(json!({"kind": "code", "path": "/local/templates/a\nb/header.php", "text": "<?"}));
    records
        .push(json!({"kind": "code", "path": "/local/templates/../../x/header.php", "text": "<?"}));
    records.push(page());
    let mut doc = fixture_doc();
    doc["records"].as_array_mut().unwrap().extend(records);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    let _ = commands::import(&dir, &file, false).await;

    assert_eq!(
        std::fs::read_to_string(main.join("layout.html")).unwrap(),
        "{% block content %}{% endblock %}<!-- own -->"
    );
    // The skeleton styles were not edited, so they are replaced with the previous site's styles.
    assert_eq!(
        std::fs::read_to_string(main.join("template_styles.css")).unwrap(),
        "body { margin: 0; }\n"
    );
    assert_eq!(
        std::fs::read_to_string(main.join("page.html")).unwrap(),
        page_html
    );
    assert!(!dir.join("local/templates/.default/layout.html").exists());
    assert!(!tmp.path().join("x").exists());
    let migration = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(
        migration.contains("- `layout.html` — was already in the project and edited"),
        "{migration}"
    );
}

// `bystrex migrate template <site template folder>`: the template name comes from the folder name.
#[test]
fn migrate_command_takes_site_template_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/site");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_bystrex"))
        .args(["migrate", "template"])
        .arg(&source)
        .current_dir(&dir)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    // Exit code 1: a MIGRATE place is left (`bitrix:sale.basket.basket.line`).
    assert_eq!(
        output.status.code(),
        Some(1),
        "{out}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        out.contains("Site template site → local/templates/site"),
        "{out}"
    );
    assert!(out.contains("MIGRATE footer.php:4"), "{out}");
    let layout = std::fs::read_to_string(dir.join("local/templates/site/layout.html")).unwrap();
    assert!(layout.contains("{% block content %}{% endblock %}"));
    assert!(dir.join("local/templates/site/page.html").is_file());
}
