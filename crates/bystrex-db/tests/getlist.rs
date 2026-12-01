#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Element queries match the expected results: `fixtures/compat/getlist-cases.json`.
//! The fixture's data set is loaded into an in-memory database by a regular import.

use bystrex_core::sites::SiteDirs;
use std::path::PathBuf;

use bystrex_core::migrate::{PropertyRecord, Record};
use bystrex_core::schema::{IblockHeader, IblockSchema};
use bystrex_db::getlist::{self, ListParams, ListResult};
use bystrex_db::{iblocks, import, Db, DbError};
use serde_json::{json, Map, Value};

fn fixture() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/compat/getlist-cases.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// `DD.MM.YYYY HH:MM:SS` → `YYYY-MM-DD HH:MM:SS`.
fn iso(date: &Value) -> Value {
    let Some(text) = date.as_str() else {
        return Value::Null;
    };
    let (d, t) = text.split_once(' ').unwrap_or((text, "00:00:00"));
    let p: Vec<&str> = d.split('.').collect();
    json!(format!("{}-{}-{} {t}", p[2], p[1], p[0]))
}

fn record(kind: &str, mut value: Value) -> Record {
    value["kind"] = json!(kind);
    Record::from_value(value).unwrap()
}

/// Import records from the fixture's data set.
fn records(data: &Value) -> (Vec<Record>, Vec<IblockSchema>) {
    let mut out = Vec::new();
    let mut schemas = Vec::new();
    let mut codes = std::collections::HashMap::new();
    let mut enums = std::collections::HashMap::new();
    for ib in data["iblocks"].as_array().unwrap() {
        let code = ib["code"].as_str().unwrap();
        codes.insert(ib["id"].as_i64().unwrap(), code.to_owned());
        let header =
            json!({"code": code, "id": ib["id"], "name": ib["name"], "type_id": ib["type"]});
        out.push(record("iblock", header.clone()));
        let mut props = Vec::new();
        for p in ib["properties"].as_array().unwrap() {
            let kind = match p["type"].as_str().unwrap() {
                "L" => "enum",
                "N" => "number",
                "E" => "element",
                _ => "string",
            };
            let mut variants: Vec<&Value> = p["enum"].as_array().into_iter().flatten().collect();
            variants.sort_by_key(|v| (v["sort"].as_i64(), v["id"].as_i64()));
            let mut prop = json!({
                "iblock": code, "code": p["code"], "name": p["name"], "type": kind,
                "multiple": p["multiple"], "legacy_id": p["id"],
                "values": variants.iter().map(|v| v["value"].clone()).collect::<Vec<_>>(),
            });
            for v in &variants {
                let text = v["value"].as_str().unwrap();
                prop["value_ids"][text] = v["id"].clone();
                prop["value_xml_ids"][text] = v["xml_id"].clone();
                enums.insert(v["id"].as_i64().unwrap(), v["value"].clone());
            }
            let record: PropertyRecord = serde_json::from_value(prop.clone()).unwrap();
            props.push(record.property);
            out.push(record_property(prop));
        }
        schemas.push(IblockSchema {
            header: serde_json::from_value::<IblockHeader>(header).unwrap(),
            properties: props,
            landings: Vec::new(),
            file: String::new(),
        });
    }
    for s in data["sections"].as_array().unwrap() {
        out.push(record(
            "section",
            json!({
                "iblock": codes[&s["iblock_id"].as_i64().unwrap()], "id": s["id"],
                "xml_id": format!("S-{}", s["id"]),
                "parent_xml_id": s["parent_id"].as_i64().map(|p| format!("S-{p}")),
                "code": s["code"], "name": s["name"], "sort": s["sort"], "active": s["active"] == "Y",
            }),
        ));
    }
    for e in data["elements"].as_array().unwrap() {
        let mut props = Map::new();
        for (code, v) in e["props"].as_object().unwrap() {
            let is_enum = |v: &Value| v.as_i64().and_then(|id| enums.get(&id)).cloned();
            let value = match (code.as_str(), v) {
                ("COLOR" | "SIZES", Value::Array(list)) => {
                    Value::Array(list.iter().map(|x| is_enum(x).unwrap()).collect())
                }
                ("COLOR" | "SIZES", x) => is_enum(x).unwrap(),
                (_, x) => x.clone(),
            };
            props.insert(code.clone(), value);
        }
        let extra: Vec<String> = e["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| format!("S-{s}"))
            .collect();
        out.push(record(
            "element",
            json!({
                "iblock": codes[&e["iblock_id"].as_i64().unwrap()], "id": e["id"],
                "xml_id": e["xml_id"], "code": e["code"].as_str().unwrap_or(""),
                "name": e["name"], "sort": e["sort"], "active": e["active"] == "Y",
                "section_xml_id": e["section_id"].as_i64().map(|s| format!("S-{s}")),
                "extra_section_xml_ids": extra,
                "active_from": iso(&e["active_from"]), "active_to": iso(&e["active_to"]),
                "props": props,
            }),
        ));
    }
    (out, schemas)
}

fn record_property(prop: Value) -> Record {
    record("property", prop)
}

async fn load(data: &Value) -> Db {
    let db = Db::memory().await.unwrap();
    let (records, schemas) = records(data);
    let report = import::run(&db, records.into_iter().map(Ok)).await.unwrap();
    assert_eq!(report.error_count, 0, "{:?}", report.errors);
    iblocks::sync(&db, &schemas, &SiteDirs::default(), &[])
        .await
        .unwrap();
    db
}

fn params(case: &Value, now: &str) -> ListParams {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect()
    };
    ListParams {
        order: Some(case["order"].clone()).filter(|v| !v.is_null()),
        filter: case["filter"].as_object().cloned().unwrap_or_default(),
        group: case.get("group_by").map(strings),
        nav: Some(case["nav"].clone()).filter(|v| !v.is_null()),
        select: case
            .get("select")
            .map_or_else(|| vec!["ID".into()], strings),
        template: case["template_row"] == true,
        now: Some(now.to_owned()),
    }
}

fn same_row(want: &Value, got: &Map<String, Value>) -> bool {
    let want = want.as_object().unwrap();
    want.len() == got.len()
        && want.iter().all(|(k, w)| match (w, got.get(k)) {
            (Value::String(s), Some(Value::String(g))) if s == "*" => !g.is_empty(),
            (w, Some(g)) => w == g,
            _ => false,
        })
}

fn check(case: &Value, result: Result<ListResult, DbError>) -> Result<(), String> {
    if case.get("expect_error").is_some() {
        return match result {
            Err(DbError::InvalidArgument(_)) => Ok(()),
            other => Err(format!("an argument error was expected, got {other:?}")),
        };
    }
    let result = result.map_err(|e| e.to_string())?;
    let unordered = case["expect_unordered"] == true;
    if let Some(count) = case.get("expect_count") {
        let want = count.as_u64();
        (result.count == want)
            .then_some(())
            .ok_or(format!("count {:?}", result.count))?;
    }
    if let Some(ids) = case.get("expect_ids") {
        let mut want: Vec<i64> = ids
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let mut got: Vec<i64> = (result.rows.iter())
            .map(|r| r["ID"].as_str().unwrap().parse().unwrap())
            .collect();
        if unordered {
            want.sort_unstable();
            got.sort_unstable();
        }
        (want == got)
            .then_some(())
            .ok_or(format!("ID {got:?}, expected {want:?}"))?;
    }
    if let Some(rows) = case.get("expect_rows") {
        let mut left: Vec<&Map<String, Value>> = result.rows.iter().collect();
        for (i, want) in rows.as_array().unwrap().iter().enumerate() {
            let at = if unordered {
                left.iter().position(|g| same_row(want, g))
            } else {
                (i < left.len() && same_row(want, left[i])).then_some(i)
            };
            let at = at.ok_or(format!("row {want} not found in {:?}", result.rows))?;
            if unordered {
                left.remove(at);
            }
        }
        (rows.as_array().unwrap().len() == result.rows.len())
            .then_some(())
            .ok_or("extra rows".to_owned())?;
    }
    if let Some(keys) = case.get("expect_keys") {
        let got: Vec<&String> = result.rows[0].keys().collect();
        let want: Vec<&str> = keys
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k.as_str().unwrap())
            .collect();
        (got == want).then_some(()).ok_or(format!("keys {got:?}"))?;
    }
    if let Some(subset) = case.get("expect_row_subset") {
        for (k, w) in subset.as_object().unwrap() {
            let g = result.rows[0].get(k);
            (g == Some(w))
                .then_some(())
                .ok_or(format!("{k}: {g:?}, expected {w}"))?;
        }
    }
    if let Some(nav) = case.get("expect_nav") {
        let got = serde_json::to_value(result.nav).unwrap();
        (&got == nav)
            .then_some(())
            .ok_or(format!("navigation {got}"))?;
    }
    Ok(())
}

#[tokio::test]
async fn selections_match_reference() {
    let fixture = fixture();
    let db = load(&fixture["dataset"]).await;
    let now = fixture["now"].as_str().unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    let mut failed = Vec::new();
    for case in cases {
        let result = getlist::list(&db, &params(case, now)).await;
        if let Err(why) = check(case, result) {
            failed.push(format!("{}: {why}", case["id"].as_str().unwrap()));
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {} did not match:\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}
