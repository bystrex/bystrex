#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `bystrex migrate verify`: the sample site's legacy addresses from
//! `fixtures/migrate.json` open; a loss and a title mismatch are visible.

mod common;

use bystrex_web::verify::{self, Expect, Source, Target, VerifyReport};
use bystrex_web::verify_html::report_html;
use bystrex_web::{AppState, Mode};
use common::TestSite;

async fn run(state: &AppState, extra: Vec<Target>) -> VerifyReport {
    let (mut targets, skipped) = verify::targets(state).await.unwrap();
    targets.extend(extra);
    verify::verify(state, targets, skipped).await.unwrap()
}

fn find<'a>(report: &'a VerifyReport, path: &str) -> &'a verify::Check {
    report
        .checks
        .iter()
        .find(|c| c.path == path)
        .unwrap_or_else(|| panic!("no {path}: {report:#?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn fixture_site_loses_no_addresses() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    let report = run(&state, Vec::new()).await;
    assert!(report.ok(), "{report:#?}");
    assert_eq!(report.mismatched, 0, "{report:#?}");
    // An inactive draft is not checked: the previous site did not show it either.
    assert_eq!(report.skipped, 1, "{report:#?}");
    // A legacy Cyrillic element address, an address with `?ID=`, a page and a rule.
    let office = find(&report, "/новости/компания/2026/открытие-нового-офиса/");
    assert_eq!(office.final_status, 200);
    assert_eq!(find(&report, "/news/detail.php?ID=102").final_status, 200);
    assert_eq!(find(&report, "/about/index.php").final_status, 200);
    let rule = find(&report, "/company.html");
    assert_eq!(rule.status, 301);
    assert_eq!(rule.final_path.as_deref(), Some("/about/"));
}

#[tokio::test(flavor = "multi_thread")]
async fn lost_and_mismatched_addresses_are_reported() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    // An address from the old site's sitemap that the new one lacks, and a page
    // whose title changed after the export.
    let gone = Target {
        path: "/news/net-takoy/".into(),
        source: Source::Sitemap,
        expect: Expect::default(),
    };
    let changed = Target {
        path: "/about/".into(),
        source: Source::Sitemap,
        expect: Expect {
            title: Some("A completely different title".into()),
            ..Expect::default()
        },
    };
    // Keywords the new page does not output.
    let keywords = Target {
        path: "/news/detail.php?ID=102".into(),
        source: Source::Sitemap,
        expect: Expect {
            keywords: Some("office, move".into()),
            ..Expect::default()
        },
    };
    let report = run(&state, vec![gone, changed, keywords]).await;
    assert!(!report.ok());
    assert_eq!(report.lost, 1, "{report:#?}");
    let gone = find(&report, "/news/net-takoy/");
    assert!(gone.lost);
    assert_eq!(gone.final_status, 404);
    let changed = find(&report, "/about/");
    assert!(!changed.lost);
    assert_eq!(changed.problems.len(), 1, "{changed:#?}");
    assert!(changed.problems[0].starts_with("title:"), "{changed:#?}");
    let keywords = report
        .checks
        .iter()
        .find(|c| c.path == "/news/detail.php?ID=102" && !c.problems.is_empty())
        .unwrap_or_else(|| panic!("{report:#?}"));
    assert!(
        keywords.problems[0].starts_with("keywords:"),
        "{keywords:#?}"
    );
    assert_eq!(report.mismatched, 2);
}

/// Attack: an address with markup from the export or sitemap does not run in the report.
#[tokio::test(flavor = "multi_thread")]
async fn report_escapes_addresses() {
    let site = TestSite::new().await;
    let state = site.state(Mode::Serve).await;
    let hostile = Target {
        path: "/x/\"><script>alert(1)</script>".into(),
        source: Source::Sitemap,
        expect: Expect::default(),
    };
    let report = run(&state, vec![hostile]).await;
    let html = report_html(&report);
    assert!(!html.contains("<script>"), "{html}");
    assert!(html.contains("&lt;script&gt;"));
    assert!(
        !html.contains("http://") && !html.contains("https://"),
        "external resources"
    );
}
