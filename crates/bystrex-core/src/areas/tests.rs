#![allow(clippy::unwrap_used)]

use super::*;

fn find_for(show: Show, current: &str, path: &str, recursive: bool) -> Vec<String> {
    candidates(&Lookup {
        show,
        suffix: "inc",
        recursive,
        path,
        current,
    })
}

#[test]
fn paths_map_into_areas() {
    assert_eq!(
        rel("/include/phone.php").as_deref(),
        Some("include/phone.html")
    );
    assert_eq!(
        rel("/about/sect_inc.php").as_deref(),
        Some("about/sect_inc.html")
    );
    assert_eq!(rel("/a/b.HTM").as_deref(), Some("a/b.html"));
    assert_eq!(rel("/a/b").as_deref(), Some("a/b.html"));
    for bad in [
        "",
        "/",
        "/../etc/passwd",
        "/a/../../b.php",
        "/.hidden/x.php",
        "/a//b.php",
        "/a/b.txt",
        "/a/b\\c.php",
        "/a/b c.php",
        "/a/.php",
        "/a\0/b.php",
    ] {
        assert_eq!(rel(bad), None, "{bad:?}");
    }
    assert_eq!(rel(&format!("/{}", "a/".repeat(20))), None);
}

#[test]
fn bitrix_lookup_order() {
    assert_eq!(
        find_for(Show::Page, "/about/", "", true),
        ["areas/about/index_inc.html"]
    );
    assert_eq!(
        find_for(Show::Sect, "/about/team/", "", true),
        [
            "areas/about/team/sect_inc.html",
            "areas/about/sect_inc.html",
            "areas/sect_inc.html"
        ]
    );
    assert_eq!(
        find_for(Show::Sect, "/about/team/", "", false),
        ["areas/about/team/sect_inc.html"]
    );
    assert_eq!(
        find_for(Show::Page, "/", "", true),
        ["areas/index_inc.html"]
    );
    assert_eq!(
        find_for(Show::Page, "/news/detail.php", "", true),
        ["areas/news/detail_inc.html"]
    );
    assert_eq!(
        find_for(Show::File, "/about/", "/include/phone.php", true),
        ["areas/include/phone.html"]
    );
    assert_eq!(
        find_for(Show::File, "/about/", "phone.php", true),
        ["areas/about/phone.html"]
    );
    // The site template folder is the folder itself, except component templates and `layout.html`.
    for (path, want) in [
        (
            "/local/templates/main/include_areas/phone.php",
            "local/templates/main/include_areas/phone.html",
        ),
        (
            "/bitrix/templates/corp/inc/a.php",
            "local/templates/corp/inc/a.html",
        ),
    ] {
        let shared = want
            .replace("/main/", "/.default/")
            .replace("/corp/", "/.default/");
        assert_eq!(find_for(Show::File, "/about/", path, true), [want, &shared]);
    }
    // Inside `.default` itself, without repetition.
    assert_eq!(
        find_for(Show::File, "/", "/local/templates/.default/inc/a.php", true),
        ["local/templates/.default/inc/a.html"]
    );
    for path in [
        "/local/templates/main/components/bitrix/menu/top/template.php",
        "/local/templates/main/layout.html",
        "/local/templates/../main/x.php",
        "/local/templates/main/../../x.php",
        "/local/templates/main",
    ] {
        assert!(
            find_for(Show::File, "/about/", path, true)
                .iter()
                .all(|c| !c.contains("..")
                    && !c.starts_with("local/templates/main/components")
                    && c != "local/templates/main/layout.html"),
            "{path}"
        );
    }
    // Leaving the folder and an empty path give nothing.
    assert!(find_for(Show::File, "/about/", "../../etc/passwd", true).is_empty());
    assert!(find_for(Show::File, "/about/", "", true).is_empty());
    assert!(find_for(Show::Sect, "/../x/", "", true)
        .iter()
        .all(|c| !c.contains("..")));
}

#[test]
fn write_keeps_existing_and_inerts_html() {
    let tmp = std::env::temp_dir().join(format!("bystrex-areas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let area = AreaRecord {
        path: "/include/phone.php".into(),
        html: "<b>{{ config }}</b>".into(),
        php: None,
    };
    let path = write(&tmp, &area, None).unwrap().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("{{ config }}"), "{text}");
    assert_eq!(write(&tmp, &area, Some("other")).unwrap(), None);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    let bad = AreaRecord {
        path: "/../x.php".into(),
        ..area
    };
    assert!(write(&tmp, &bad, None).is_err());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn editable_only_real_area_files() {
    let tmp = std::env::temp_dir().join(format!("bystrex-areas-edit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for rel in [
        "areas/include/phone.html",
        "local/templates/main/include_areas/phone.html",
        "local/templates/main/layout.html",
        "local/templates/main/components/bx/menu/top/template.html",
        "pages/index.html",
        "bystrex.toml",
    ] {
        let path = tmp.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
    }
    assert!(editable(&tmp, "areas/include/phone.html").is_some());
    assert!(editable(&tmp, "local/templates/main/include_areas/phone.html").is_some());
    for bad in [
        "local/templates/main/layout.html",
        "local/templates/main/components/bx/menu/top/template.html",
        "pages/index.html",
        "bystrex.toml",
        "areas/include/missing.html",
        "areas/../bystrex.toml",
        "areas/include/../../pages/index.html",
        "/etc/passwd",
        "areas/include",
    ] {
        assert!(editable(&tmp, bad).is_none(), "{bad}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(tmp.join("pages"), tmp.join("areas/linked")).unwrap();
        assert!(editable(&tmp, "areas/linked/index.html").is_none());
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
