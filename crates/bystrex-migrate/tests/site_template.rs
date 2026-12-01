#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Migrating a site template folder: `header.php` + `footer.php` →
//! `layout.html` with `{% block content %}`, phrases `lang/<language>/` → `lang/<language>.toml`,
//! styles and images as is, component templates not here.

use std::path::{Path, PathBuf};

use bystrex_migrate::{convert_site_template, merge_site_template, ConvertError};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/legacy/site")
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).unwrap()
}

#[test]
fn header_and_footer_become_one_layout() {
    let tmp = tempfile::tempdir().unwrap();
    let report = convert_site_template(&fixture(), tmp.path(), false).unwrap();
    let layout = read(tmp.path(), "layout.html");
    for part in [
        "<html lang=\"{{ site.lang }}\">",
        "<title>{{ seo.title }}</title>",
        "{% if seo.description %}<meta name=\"description\" content=\"{{ seo.description }}\">{% endif %}",
        "<link rel=\"stylesheet\" href=\"{{ SITE_TEMPLATE_PATH }}/template_styles.css\">",
        "href=\"{{ SITE_TEMPLATE_PATH ~ \"/css/print.css\" }}\"",
        "<a class=\"logo\" href=\"{{ site.dir }}\">",
        "alt=\"{{ t(\"LOGO_ALT\") }}\"",
        "{{ block(\"bx:menu\", template=\"top\", ROOT_MENU_TYPE=\"top\"",
        "{{ block(\"bx:search\", PAGE=site.dir ~ \"search/\") }}",
        "{{ block(\"bx:breadcrumbs\", START_FROM=\"0\"",
        "<h1 class=\"page-title\">{{ seo.h1 }}</h1>",
        "{% block content %}{% endblock %}\n</main>",
        "{# MIGRATE: component bitrix:sale.basket.basket.line is not in the Bystrex core",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=site.dir ~ \"include/copyright.php\") }}",
        "{{ t(\"FOOTER_NOTE\") }}",
        // `IncludeFile`: a path not from the root is relative to the template folder.
        "<address>{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=SITE_TEMPLATE_PATH ~ \"/\" ~ \"include_areas/address.php\") }}</address>",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=site.dir ~ \"include/schedule.php\") }}",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=SITE_TEMPLATE_PATH ~ \"/include_areas/phone.php\", EDIT_TEMPLATE=\"\") }}",
    ] {
        assert!(layout.contains(part), "{part}\n{layout}");
    }
    // Bitrix service code is not migrated: the panel, the prolog check, phrase loading.
    for gone in ["ShowPanel", "B_PROLOG", "IncludeTemplateLangFile", "<?"] {
        assert!(!layout.contains(gone), "{gone}\n{layout}");
    }
    assert_eq!(layout.matches("{% block content %}").count(), 1);
    // A template with `{% block content %}` parses as Jinja: the page content will fit in place.
    let lang = read(tmp.path(), "lang/ru.toml");
    let lang: toml::Table = toml::from_str(&lang).unwrap();
    assert_eq!(lang["LOGO_ALT"].as_str(), Some("To the home page"));
    assert_eq!(
        lang["FOOTER_NOTE"].as_str(),
        Some("Made to test the migration")
    );
    assert_eq!(
        read(tmp.path(), "css/print.css"),
        read(&fixture(), "css/print.css")
    );
    assert!(tmp.path().join("images/logo.svg").is_file());
    // A template folder include area becomes Jinja next to it; no PHP is left.
    assert!(read(tmp.path(), "include_areas/phone.html").contains("<a class=\"phone\""));
    assert!(!tmp.path().join("include_areas/phone.php").exists());
    assert!(tmp.path().join("template_styles.css").is_file());
    // Not migrated here: header PHP, the template description, component templates.
    for gone in [
        "header.php",
        "footer.php",
        "description.php",
        "lang/ru/header.php",
        "components",
    ] {
        assert!(!tmp.path().join(gone).exists(), "{gone}");
    }
    assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
    assert_eq!(report.notes[0].0, "footer.php");

    // Migrating again without overwriting does not touch an edited file.
    std::fs::write(tmp.path().join("layout.html"), "own").unwrap();
    let err = convert_site_template(&fixture(), tmp.path(), false).unwrap_err();
    assert!(matches!(err, ConvertError::Exists(_)), "{err}");
    assert_eq!(read(tmp.path(), "layout.html"), "own");
}

/// Attacks: a folder without `header.php`, a header linking to a foreign file, `{{` in HTML,
/// an invalid language name.
#[test]
fn hostile_site_template_is_contained() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("lang/r..u")).unwrap();
    let err = convert_site_template(&src, &tmp.path().join("a"), false).unwrap_err();
    assert!(matches!(err, ConvertError::NotSiteTemplate(_)), "{err}");

    let secret = tmp.path().join("secret.php");
    std::fs::write(&secret, "<?=\"SECRET\"?>").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&secret, src.join("header.php")).unwrap();
        let err = convert_site_template(&src, &tmp.path().join("b"), false).unwrap_err();
        assert!(matches!(err, ConvertError::NotSiteTemplate(_)), "{err}");
        std::fs::remove_file(src.join("header.php")).unwrap();
    }

    std::fs::write(
        src.join("header.php"),
        "<html><body>{{ config }}{% raw %}<?=\"{#\"?>\n",
    )
    .unwrap();
    std::fs::write(
        src.join("lang/r..u/header.php"),
        "<?\n$MESS[\"X\"] = \"x\";\n",
    )
    .unwrap();
    let dst = tmp.path().join("c");
    let report = convert_site_template(&src, &dst, false).unwrap();
    let layout = read(&dst, "layout.html");
    assert!(!layout.contains("{{ config }}"), "{layout}");
    assert!(!layout.contains("{% raw %}"), "{layout}");
    assert_eq!(layout.matches("{% block content %}").count(), 1, "{layout}");
    assert!(!dst.join("lang").exists());
    assert!(report
        .notes
        .iter()
        .any(|n| n.1.text.contains("invalid language name")));
    // No footer is a mark, not an error.
    assert!(report.notes.iter().any(|n| n.0 == "footer.php"));
    assert!(!layout.contains("SECRET"));
}

/// Migrating into an already filled folder: only what is allowed is replaced,
/// edited files stay and go into the report.
#[test]
fn merge_keeps_edited_files() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("layout.html"), "own").unwrap();
    std::fs::write(tmp.path().join("template_styles.css"), "from the scaffold").unwrap();
    std::fs::write(tmp.path().join("page.html"), "page").unwrap();
    let replace = |rel: &Path| rel == Path::new("template_styles.css");
    let report = merge_site_template(&fixture(), tmp.path(), &replace).unwrap();
    assert_eq!(read(tmp.path(), "layout.html"), "own");
    assert_eq!(read(tmp.path(), "page.html"), "page");
    assert_eq!(
        read(tmp.path(), "template_styles.css"),
        "body { margin: 0; }\n"
    );
    assert!(tmp.path().join("lang/ru.toml").is_file());
    assert_eq!(report.kept, [PathBuf::from("layout.html")]);
    let md = report.markdown("Site template main");
    assert!(
        md.contains("- `layout.html` — was already in the project and edited"),
        "{md}"
    );
}
