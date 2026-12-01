#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Reference tables (the equivalent of Highload blocks): `reference` and `reference_item`
//! records are migrated, the smart filter labels values with record names, and
//! the legacy filter address is built by the external code, as in Bitrix.
//! Attack: a record name with markup is output escaped.

mod common;

use axum::http::StatusCode;
use bystrex_db::project_import;
use bystrex_web::Mode;
use common::{get, TestSite};
use serde_json::{json, Value};

fn records() -> Value {
    json!({"manifest": {"format": 1, "source": "test"}, "records": [
        {"kind": "reference", "code": "brand_ref", "name": "Brands",
         "fields": [{"code": "UF_DESCRIPTION", "name": "Description", "type": "text"}]},
        {"kind": "reference_item", "reference": "brand_ref", "id": 1, "xml_id": "acme",
         "name": "Acme <script>alert(1)</script>", "sort": 200,
         "props": {"UF_DESCRIPTION": "Old brand"}},
        {"kind": "reference_item", "reference": "brand_ref", "id": 2, "xml_id": "Bolt",
         "name": "Bolt", "sort": 100},
        {"kind": "iblock", "code": "goods", "name": "Products", "url_list": "#SITE_DIR#/goods/",
         "url_element": "#SITE_DIR#/goods/#ELEMENT_CODE#/", "filter_urls": "bitrix"},
        {"kind": "property", "iblock": "goods", "code": "BRAND", "name": "Brand",
         "type": "reference", "reference": "brand_ref", "filterable": true},
        {"kind": "element", "iblock": "goods", "xml_id": "g1", "code": "g1", "name": "Nail",
         "props": {"BRAND": "acme"}},
        {"kind": "element", "iblock": "goods", "xml_id": "g2", "code": "g2", "name": "Screw",
         "props": {"BRAND": "Bolt"}},
        {"kind": "element", "iblock": "goods", "xml_id": "g3", "code": "g3", "name": "Nut",
         "props": {"BRAND": "acme"}}
    ]})
}

async fn site() -> TestSite {
    let site = TestSite::new().await;
    site.write(
        "local/templates/main/goods.html",
        "{% extends \"layout.html\" %}{% block content %}\
         <script id=\"dump\" type=\"application/json\">{{ {\
         \"items\": elements | map(attribute=\"code\") | list, \"filter\": filter} | tojson }}\
         </script><ul>{% for f in filter.facets %}{% for v in f.values %}\
         <li class=\"facet\">{{ v.label }}</li>{% endfor %}{% endfor %}</ul>{% endblock %}",
    );
    site.write(
        "local/templates/main/goods.element.html",
        "{{ element.name }}",
    );
    let file = site.root().join("goods.json");
    std::fs::write(&file, records().to_string()).unwrap();
    let outcome = project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 0, "{:?}", outcome.report.errors);
    site
}

fn dump(body: &str) -> Value {
    let start = body
        .find("<script id=\"dump\" type=\"application/json\">")
        .unwrap();
    let rest = &body[start..];
    let json = &rest[rest.find('>').unwrap() + 1..rest.find("</script>").unwrap()];
    serde_json::from_str(json).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn filter_shows_reference_names_and_keeps_bitrix_urls() {
    let site = site().await;
    let project = bystrex_core::Project::load(site.root()).unwrap();
    let reference = project
        .references
        .iter()
        .find(|r| r.code == "brand_ref")
        .unwrap();
    assert_eq!(reference.properties[0].code, "UF_DESCRIPTION");

    let state = site.state(Mode::Serve).await;
    let reply = get(&state, "/goods/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert!(!reply.body.contains("<script>alert"), "{}", reply.body);
    assert!(
        reply.body.contains("<li class=\"facet\">Bolt</li>"),
        "{}",
        reply.body
    );
    let page = dump(&reply.body);
    let values = page["filter"]["facets"][0]["values"].as_array().unwrap();
    let bolt = values.iter().find(|v| v["label"] == "Bolt").unwrap();
    // The legacy Bitrix address: the external code in lowercase.
    assert_eq!(bolt["url"], "/goods/filter/brand-is-bolt/apply/");

    // The legacy filter address serves the same selection.
    let reply = get(&state, "/goods/filter/brand-is-acme/apply/").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let page = dump(&reply.body);
    let mut items: Vec<String> = serde_json::from_value(page["items"].clone()).unwrap();
    items.sort();
    assert_eq!(items, ["g1", "g3"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn reference_items_are_stored_and_replaced() {
    let site = site().await;
    let list = bystrex_db::references::list(&site.db, "brand_ref", 100, 0)
        .await
        .unwrap();
    let codes: Vec<&str> = list.iter().map(|i| i.xml_id.as_str()).collect();
    assert_eq!(codes, ["Bolt", "acme"], "by sort order");
    assert_eq!(list[1].props["UF_DESCRIPTION"], "Old brand");
    assert_eq!(list[1].legacy_id, Some(1));

    // A repeated import updates the record rather than adding one; foreign input is rejected.
    let doc = json!({"manifest": {"format": 1, "source": "test"}, "records": [
        {"kind": "reference_item", "reference": "brand_ref", "xml_id": "acme", "name": "Акме"},
        {"kind": "reference_item", "reference": "../etc", "xml_id": "x", "name": "x"},
        {"kind": "reference_item", "reference": "brand_ref", "xml_id": " ", "name": "x"},
        {"kind": "reference_item", "reference": "brand_ref", "xml_id": "big", "name": "x",
         "props": {"UF_X": "x".repeat(70_000)}},
        {"kind": "reference", "code": "goods", "name": "Infoblock interception"},
        {"kind": "reference", "code": "bad", "name": "Bad fields",
         "fields": [{"code": "UF_XML_ID", "name": "x", "type": "string"}]},
        {"kind": "delete", "entity": "reference_item", "reference": "brand_ref", "xml_id": "Bolt"},
        {"kind": "delete", "entity": "reference_item", "reference": "brand_ref", "xml_id": "no such one"},
        {"kind": "delete", "entity": "reference_item", "reference": "../etc", "xml_id": "x"}
    ]});
    let file = site.root().join("again.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    let outcome = project_import::import_file(&site.db, site.root(), &file, None)
        .await
        .unwrap();
    assert_eq!(outcome.report.error_count, 6, "{:?}", outcome.report.errors);
    let list = bystrex_db::references::list(&site.db, "brand_ref", 100, 0)
        .await
        .unwrap();
    // Synchronization removed «Болт»; a nonexistent record is skipped.
    assert_eq!(list.len(), 1);
    let acme = list.iter().find(|i| i.xml_id == "acme").unwrap();
    assert_eq!((acme.name.as_str(), acme.sort), ("Акме", 100));
    let goods = std::fs::read_to_string(site.root().join("schema/goods.auto.toml")).unwrap();
    assert!(
        goods.contains("[iblock]") && !goods.contains("[reference]"),
        "{goods}"
    );
    assert!(!site.root().join("schema/bad.auto.toml").exists());
}
