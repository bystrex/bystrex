#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bx:main.include`: include areas from `areas/` by the rules of
//! `bitrix:main.include`.

mod common;

use axum::http::StatusCode;
use bystrex_web::Mode;
use common::{get, TestSite};

fn put(site: &TestSite, rel: &str, text: &str) {
    let path = site.root().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn page(site: &TestSite, rel: &str, body: &str) {
    put(
        site,
        &format!("pages/{rel}"),
        &format!("---\ntitle: Areas\n---\n{body}"),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn areas_follow_bitrix_lookup() {
    let site = TestSite::new().await;
    put(
        &site,
        "areas/zone/index_inc.html",
        "<i id=\"page\">{{ seo.title }}</i>",
    );
    put(&site, "areas/sect_inc.html", "<i id=\"sect\">root</i>");
    put(
        &site,
        "areas/include/phone.html",
        "<i id=\"file\">+7 000</i>{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"inner.php\") }}",
    );
    put(
        &site,
        "areas/zone/team/inner.html",
        "<i id=\"inner\">{{ request.path }}</i>",
    );
    page(
        &site,
        "zone/index.html",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"page\", AREA_FILE_SUFFIX=\"inc\", EDIT_TEMPLATE=\"\") }}",
    );
    page(
        &site,
        "zone/team.html",
        "{{ block(\"bitrix:main.include\", AREA_FILE_SHOW=\"sect\", AREA_FILE_RECURSIVE=\"Y\") }}\
         {{ block(\"bx:main.include\", AREA_FILE_SHOW=\"sect\", AREA_FILE_RECURSIVE=\"N\") }}|\
         {{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"#SITE_DIR#include/phone.php\") }}\
         {{ block(\"bx:main.include\", AREA_FILE_SHOW=\"page\") }}",
    );
    let state = site.state(Mode::Dev).await;
    let reply = get(&state, "/zone/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(
        reply.body.contains("<i id=\"page\">Areas</i>"),
        "{}",
        reply.body
    );

    let reply = get(&state, "/zone/team/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = &reply.body;
    // `sect` recursively, from the root; without recursion there is nothing in the page folder.
    assert!(body.contains("<i id=\"sect\">root</i>|"), "{body}");
    assert_eq!(body.matches("id=\"sect\"").count(), 1, "{body}");
    // A nested area with a relative path: from the page folder.
    assert!(
        body.contains("<i id=\"file\">+7 000</i><i id=\"inner\">/zone/team/</i>"),
        "{body}"
    );
    // The page has no `team_inc` area: empty, no error.
    assert!(!body.contains("id=\"page\""), "{body}");
}

/// Attacks: leaving `areas/` and the template folder, a link to a foreign file, a hidden
/// file, a component template and `layout.html` instead of an area, an area that
/// includes itself, unknown parameters. The server does not crash.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_areas_are_contained() {
    let site = TestSite::new().await;
    let secret = site.root().join("secret.html");
    std::fs::write(&secret, "SECRET").unwrap();
    put(&site, "areas/include/ok.html", "<b class=\"area-ok\"></b>");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, site.root().join("areas/include/link.html")).unwrap();
    put(&site, "areas/include/.hidden.html", "HIDDEN");
    let tpl = "local/templates/main";
    put(
        &site,
        &format!("{tpl}/include_areas/ok.html"),
        "<b class=\"tpl-ok\"></b>",
    );
    put(
        &site,
        &format!("{tpl}/components/bx/x/flat/template.html"),
        "COMPTPL",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        &secret,
        site.root().join(format!("{tpl}/include_areas/link.html")),
    )
    .unwrap();
    // The shared `.default` folder: a fallback, the site template wins; a link to the folder
    // is not followed.
    let shared = "local/templates/.default";
    put(&site, &format!("{shared}/include_areas/ok.html"), "SHADOW");
    put(
        &site,
        &format!("{shared}/include_areas/common.html"),
        "<b class=\"shared-ok\"></b>",
    );
    put(
        &site,
        &format!("{shared}/components/bx/x/flat/template.html"),
        "COMPTPL",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        site.root().join("areas/include"),
        site.root().join(format!("{shared}/inc")),
    )
    .unwrap();
    put(
        &site,
        "areas/include/loop.html",
        "x{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"/include/loop.php\") }}",
    );
    let call = |path: &str| {
        format!("{{{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"{path}\") }}}}")
    };
    page(
        &site,
        "quiet.html",
        &[
            call("../secret.php"),
            call("/../secret.php"),
            call("/include/../../secret.php"),
            call("/include/link.php"),
            call("/include/.hidden.php"),
            call("/include/ok.txt"),
            call("/include/ok.php"),
            call("/local/templates/main/include_areas/ok.php"),
            call("/local/templates/main/include_areas/link.php"),
            call("/local/templates/main/components/bx/x/flat/template.php"),
            call("/local/templates/main/layout.php"),
            call("/local/templates/main/../../secret.php"),
            call("/bitrix/templates/../secret.php"),
            call("/local/templates/main/include_areas/common.php"),
            call("/local/templates/main/inc/ok.php"),
            call("/local/templates/main/components/bx/x/flat/template.php"),
        ]
        .concat(),
    );
    page(&site, "loop.html", &call("/include/loop.php"));
    page(
        &site,
        "show.html",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"eval\") }}",
    );
    page(
        &site,
        "param.html",
        "{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=\"/include/ok.php\", EVIL=\"1\") }}",
    );
    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/quiet/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("SECRET"), "{}", reply.body);
    assert!(!reply.body.contains("HIDDEN"), "{}", reply.body);
    assert_eq!(reply.body.matches("area-ok").count(), 1, "{}", reply.body);
    assert_eq!(reply.body.matches("tpl-ok").count(), 1, "{}", reply.body);
    assert!(!reply.body.contains("COMPTPL"), "{}", reply.body);
    assert!(!reply.body.contains("SHADOW"), "{}", reply.body);
    assert_eq!(reply.body.matches("shared-ok").count(), 1, "{}", reply.body);
    assert_eq!(reply.body.matches("</html>").count(), 1, "{}", reply.body);
    for path in ["/loop/", "/show/", "/param/"] {
        let reply = get(&state, path).await;
        assert_eq!(
            reply.status,
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}: {}",
            reply.body
        );
    }
    let reply = get(&state, "/quiet/").await;
    assert_eq!(reply.status, StatusCode::OK);
}

/// `bystrex check` parses areas too: syntax, untranslated places,
/// unknown blocks; it names a link and a hidden file the server does not read.
#[tokio::test(flavor = "multi_thread")]
async fn check_scans_areas() {
    let site = TestSite::new().await;
    put(&site, "areas/ok.html", "<b>{{ site.name }}</b>");
    put(&site, "areas/include/broken.html", "{% if %}");
    put(
        &site,
        "areas/include/left.html",
        "<p>\n{# MIGRATE: CModule::IncludeModule #}\n{{ block(\"bx:no.such\") }}</p>",
    );
    put(&site, "areas/.hidden.html", "x");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        site.root().join("areas/ok.html"),
        site.root().join("areas/link.html"),
    )
    .unwrap();

    let report = bystrex_web::check(site.root()).await;
    let has = |code: &str, file: &str, line: Option<u32>| {
        report
            .diagnostics
            .iter()
            .any(|d| d.code == code && d.file == file && (line.is_none() || d.line == line))
    };
    assert!(
        has("BX501", "areas/include/broken.html", None),
        "{:#?}",
        report.diagnostics
    );
    assert!(
        has("BX507", "areas/include/left.html", Some(2)),
        "{:#?}",
        report.diagnostics
    );
    assert!(
        has("BX508", "areas/include/left.html", Some(3)),
        "{:#?}",
        report.diagnostics
    );
    assert!(
        has("BX509", "areas/.hidden.html", None),
        "{:#?}",
        report.diagnostics
    );
    #[cfg(unix)]
    assert!(
        has("BX509", "areas/link.html", None),
        "{:#?}",
        report.diagnostics
    );
    assert!(
        !report.diagnostics.iter().any(|d| d.file == "areas/ok.html"),
        "{:#?}",
        report.diagnostics
    );
}
