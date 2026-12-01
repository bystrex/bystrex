#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Previous site pages in the export as source PHP (`php` instead of `html`):
//! component parameters become block arguments, and the "Block parameters"
//! dialog finds the call with the previous values. Page content is untrusted
//! input: the new site's template engine does not execute it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bystrex_cli::{commands, init};
use bystrex_core::block_call::{self, Arg};
use bystrex_web::probe::probe;
use bystrex_web::Mode;
use serde_json::{json, Value};

const HEADER: &str = "<?\nrequire($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/header.php\");\n";
const FOOTER: &str = "<?require($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/footer.php\");?>";

fn news_php() -> String {
    format!(
        "{HEADER}$APPLICATION->SetTitle(\"Company news\");\n\
         $APPLICATION->SetPageProperty(\"description\", \"All news\");\n?>\n\
         <?$APPLICATION->IncludeComponent(\n\t\"bitrix:news.list\",\n\t\"\",\n\tArray(\n\
         \t\t\"IBLOCK_TYPE\" => \"news\",\n\t\t\"IBLOCK_ID\" => \"3\",\n\
         \t\t\"NEWS_COUNT\" => \"2\",\n\t\t\"FIELD_CODE\" => Array(\"\", \"\"),\n\
         \t\t\"SET_TITLE\" => \"N\"\n\t),\nfalse\n);?>\n{FOOTER}"
    )
}

fn detail_php() -> String {
    format!(
        "{HEADER}$APPLICATION->SetTitle(\"News item\");?>\
         <?$APPLICATION->IncludeComponent(\"bitrix:news.detail\", \"\", Array(\
         \"IBLOCK_ID\" => \"3\", \"ELEMENT_ID\" => $_REQUEST[\"ID\"], \"SET_TITLE\" => \"N\"), false);?>\
         {FOOTER}"
    )
}

/// A title with markup, "template tags" in the text and code that is not translated.
fn hostile_php() -> String {
    format!(
        "{HEADER}$APPLICATION->SetTitle(\"<script>alert(1)</script>\");?>\
         <p>Total: {{{{ 7*7 }}}} {{% if true %}}yes{{% endif %}}</p>\
         <?echo $USER->GetLogin();?>\
         <?eval($_GET[\"x\"]);?>\
         {FOOTER}"
    )
}

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/migrate.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

async fn site(dir: &Path) {
    init::bare(dir, "https://site.test", "Site").unwrap();
    let mut doc = fixture();
    let records = doc["records"].as_array_mut().unwrap();
    records.extend([
        json!({"kind": "page", "path": "/news-all/", "legacy_path": "/news-all/index.php", "php": news_php()}),
        json!({"kind": "page", "path": "/news-one/", "php": detail_php()}),
        json!({"kind": "page", "path": "/hostile/", "php": hostile_php()}),
        json!({"kind": "page", "path": "/raw/", "title": "Raw",
               "html": "<p>{{ 7*7 }}</p>{% if true %}x{% endif %}{# c #}"}),
        json!({"kind": "audit",
               "modules": [{"id": "iblock"}, {"id": "acme.delivery"}],
               "events": [{"module": "iblock", "event": "OnAfterIBlockElementAdd",
                           "handler": "Sync::push", "file": "/local/php_interface/init.php", "line": 7}],
               "components": [{"name": "acme:promo", "path": "/local/components/acme/promo"}]}),
        // An infoblock without URL masks: the element lives only at its previous address.
        json!({"kind": "iblock", "code": "actions", "name": "Promotions"}),
        json!({"kind": "element", "iblock": "actions", "id": 201, "xml_id": "e201",
               "code": "sale", "name": "Sale",
               "legacy_path": "/actions/detail.php?ID=201"}),
    ]);
    let file = dir.with_extension("export.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(
        commands::import(dir, &file, false).await.unwrap(),
        ExitCode::SUCCESS
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn component_params_become_block_arguments() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    site(&dir).await;

    let text = std::fs::read_to_string(dir.join("pages/news-all.html")).unwrap();
    assert!(text.starts_with("---\ntitle: Company news\ndescription: All news\n"));
    assert!(
        !text.contains("header.php") && !text.contains("<?"),
        "{text}"
    );
    // The parameters dialog finds the call and sees the previous values.
    let calls = block_call::find(&text);
    assert_eq!(calls.len(), 1, "{text}");
    assert_eq!(calls[0].name, "bx:news.list");
    assert_eq!(calls[0].arg("IBLOCK_ID"), Some(&Arg::Str("3".into())));
    assert_eq!(calls[0].arg("NEWS_COUNT"), Some(&Arg::Str("2".into())));

    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();
    let list = probe(&state, "/news-all/").await.unwrap();
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(list.body.contains("New office opening"), "{}", list.body);

    let one = probe(&state, "/news-one/?ID=102").await.unwrap();
    assert_eq!(one.status, 200, "{}", one.body);
    assert!(one.body.contains("New office opening"), "{}", one.body);
    // A foreign address parameter value is "not found", without reflection in the page.
    let bad = probe(&state, "/news-one/?ID=%3Cscript%3Ex%3C/script%3E")
        .await
        .unwrap();
    assert!(!bad.body.contains("<script>x"), "{}", bad.body);
    assert!(bad.body.contains("Element not found"), "{}", bad.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn page_content_is_not_executed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    site(&dir).await;
    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();

    let raw = probe(&state, "/raw/").await.unwrap();
    assert_eq!(raw.status, 200, "{}", raw.body);
    assert!(raw.body.contains("<p>{{ 7*7 }}</p>"), "{}", raw.body);
    assert!(raw.body.contains("{% if true %}x{% endif %}{# c #}"));
    assert!(!raw.body.contains("<p>49</p>"));

    let page = probe(&state, "/hostile/").await.unwrap();
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page
        .body
        .contains("Total: {{ 7*7 }} {% if true %}yes{% endif %}"));
    assert!(!page.body.contains("<script>alert(1)"), "{}", page.body);

    // Untranslated page code goes to MIGRATION.md, not to the output.
    let notes = std::fs::read_to_string(dir.join("MIGRATION.md")).unwrap();
    assert!(notes.contains("## Pages"), "{notes}");
    assert!(
        notes.contains("`/hostile/`") && notes.contains("GetLogin"),
        "{notes}"
    );
    assert!(notes.contains("eval"), "{notes}");
    // The previous site audit is a checklist in the same file.
    assert!(notes.contains("## Old site audit"), "{notes}");
    assert!(notes.contains("- [x] `iblock`"), "{notes}");
    assert!(notes.contains("- [ ] `acme.delivery`"), "{notes}");
    assert!(
        notes.contains("`Sync::push` (/local/php_interface/init.php:7) — move to a plugin, Bystrex event `after:element.save`"),
        "{notes}"
    );
    assert!(notes.contains("- [ ] `acme:promo`"), "{notes}");
    assert!(!page.body.contains("GetLogin") && !page.body.contains("eval("));
}

/// An import without the converter (`init` starter data) writes no PHP into pages.
#[tokio::test(flavor = "multi_thread")]
async fn php_page_without_converter_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    init::bare(&dir, "https://site.test", "Site").unwrap();
    let file = dir.with_extension("one.json");
    let doc = json!({"manifest": {"format": 1, "source": "test"},
        "records": [{"kind": "page", "path": "/x/", "php": "<?echo 1;?>"}]});
    std::fs::write(&file, doc.to_string()).unwrap();
    let (project, _) = bystrex_core::Project::load_lenient(&dir);
    let db = bystrex_db::Db::open(&project.db_path()).await.unwrap();
    let outcome = bystrex_db::project_import::import_file(&db, &dir, &file, None)
        .await
        .unwrap();
    db.close().await;
    assert_eq!(outcome.report.error_count, 1);
    assert!(!dir.join("pages/x.html").exists());
}

/// An element without a mask address: the previous address is canonical, not "orphaned".
#[tokio::test(flavor = "multi_thread")]
async fn legacy_only_element_is_its_own_canonical() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("site");
    site(&dir).await;
    init::iblock_templates(&dir).unwrap();
    let state = commands::app_state(&dir, Mode::Serve).await.unwrap();
    let page = probe(&state, "/actions/detail.php?ID=201").await.unwrap();
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("Sale"), "{}", page.body);
    assert!(
        page.body
            .contains("rel=\"canonical\" href=\"https://site.test/actions/detail.php?ID=201\""),
        "{}",
        page.body
    );
}
