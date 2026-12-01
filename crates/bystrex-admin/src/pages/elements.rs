//! Infoblock element list: filter, sorting by column,
//! pagination, row menu and group actions. Changes go through
//! a write with events: plugin handlers see them the same as an edit from code.

use axum::response::Response;
use bystrex_db::getlist::{self, ListParams};
use serde_json::{json, Map, Value};

use super::element_columns::{cell, COLUMNS};
use super::element_group;
use super::iblock::{self, IblockCtx};
use super::Page;
use crate::error::AdminError;
use crate::list_settings::Screen;
use crate::params::Params;
use crate::see_other;
use crate::view::{Choice, Column, Field, Link, ListView, Pager, Row, RowAction};

const PAGE_SIZE: u64 = 20;

/// Filter conditions from the `find_*` parameters.
pub(super) fn filter(ib: &IblockCtx<'_>, q: &Params) -> Map<String, Value> {
    let mut f = Map::new();
    f.insert("IBLOCK_ID".into(), json!(ib.id));
    let mut put = |key: &str, value: Value| {
        f.insert(key.into(), value);
    };
    let name = q.text("find_name");
    if !name.is_empty() {
        put("%NAME", json!(name));
    }
    if let Some(from) = q.int("find_id_1") {
        put(">=ID", json!(from));
    }
    if let Some(to) = q.int("find_id_2") {
        put("<=ID", json!(to));
    }
    let section = q.text("find_section");
    if !section.is_empty() {
        put("SECTION_ID", json!(section.parse::<i64>().unwrap_or(0)));
        // "Including subsections" is the default.
        if q.get("find_subsections") != Some("N") {
            put("INCLUDE_SUBSECTIONS", json!("Y"));
        }
    }
    if let Some(v @ ("Y" | "N")) = q.get("find_active") {
        put("ACTIVE", json!(v));
    }
    let code = q.text("find_code");
    if !code.is_empty() {
        put("%CODE", json!(code));
    }
    let xml_id = q.text("find_xml_id");
    if !xml_id.is_empty() {
        put("XML_ID", json!(xml_id));
    }
    // Tags are a search expression, like the list filter: `sale | discount`.
    let tags = q.text("find_tags");
    if !tags.is_empty() {
        put("?TAGS", json!(tags));
    }
    f
}

/// List address with the current filter and replaced parameters.
fn url_with(ib: &IblockCtx<'_>, q: &Params, replace: &[(&str, String)]) -> String {
    let mut url = ib.list_url();
    let skip = ["IBLOCK_ID", "type", "lang"];
    for (key, value) in &q.0 {
        if skip.contains(&key.as_str()) || replace.iter().any(|(k, _)| k == key) {
            continue;
        }
        url.push_str(&format!(
            "&{}={}",
            crate::urls::enc(key),
            crate::urls::enc(value)
        ));
    }
    for (key, value) in replace {
        url.push_str(&format!("&{key}={}", crate::urls::enc(value)));
    }
    url
}

/// List address with the current filter without the given parameters.
fn url_without(ib: &IblockCtx<'_>, q: &Params, drop: &[&str]) -> String {
    let kept: Vec<(String, String)> =
        q.0.iter()
            .filter(|(k, _)| !drop.contains(&k.as_str()))
            .cloned()
            .collect();
    url_with(ib, &Params(kept), &[])
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let ib = iblock::load(page).await?;
    let q = &page.req.query;
    let screen = Screen {
        key: format!("iblock_element_list:{}", ib.id),
        defs: COLUMNS,
        by: "SORT",
        size: PAGE_SIZE,
    };
    let mut errors = Vec::new();
    if page.req.is_post() {
        if screen.submit(page).await? {
            // The saved settings are not overridden by sorting and size from the address.
            return Ok(see_other(&url_without(
                &ib,
                q,
                &["by", "order", "SIZEN_1", "PAGEN_1"],
            )));
        }
        errors = element_group::apply(page, &ib).await?;
        if errors.is_empty() {
            return Ok(see_other(&page.req.url()));
        }
    }

    let settings = screen.load(page, q).await?;
    let (by, desc, size) = (settings.by, settings.desc, settings.size);
    let number = q
        .int("PAGEN_1")
        .and_then(|p| u64::try_from(p).ok())
        .unwrap_or(1)
        .max(1);
    let params = ListParams {
        filter: filter(&ib, q),
        order: Some({
            let mut order = Map::new();
            order.insert(by.into(), json!(if desc { "DESC" } else { "ASC" }));
            // The second key keeps the order stable; when sorting by ID it does not override the first.
            order.entry("ID").or_insert(json!("DESC"));
            Value::Object(order)
        }),
        select: ["ID", "ACTIVE", "DETAIL_PAGE_URL"]
            .iter()
            .chain(&settings.columns)
            .map(|f| (*f).to_owned())
            .collect(),
        nav: Some(json!({ "nPageSize": size, "iNumPage": number })),
        ..ListParams::default()
    };
    let result = getlist::list(page.db, &params).await?;
    let total = result
        .nav
        .map_or(result.rows.len() as u64, |n| n.record_count);

    let columns = settings
        .columns
        .iter()
        .filter_map(|field| COLUMNS.iter().find(|d| d.field == *field))
        .map(|d| {
            let sorted = (d.field == by).then_some(if desc { "desc" } else { "asc" });
            let next = if sorted == Some("asc") { "desc" } else { "asc" };
            Column {
                title: d.title.into(),
                sort_url: Some(url_with(
                    &ib,
                    q,
                    &[("by", d.field.into()), ("order", next.into())],
                )),
                sorted,
            }
        })
        .collect();

    let rows = result
        .rows
        .iter()
        .map(|r| {
            let id: i64 = iblock::text(r, "ID").parse().unwrap_or(0);
            let active = iblock::text(r, "ACTIVE") == "Y";
            let edit = ib.edit_url(Some(id));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            let view_url = iblock::text(r, "DETAIL_PAGE_URL");
            if !view_url.is_empty() {
                actions.push(RowAction::link("View", view_url));
            }
            if ib.can_write() {
                actions.push(RowAction::link(
                    "Copy",
                    super::element_form::copy_url(&ib, id),
                ));
                actions.push(
                    RowAction::post("Generate symbolic code", format!("code:{id}")).confirm(
                        "The symbolic code will be replaced with one generated from the name. Continue?",
                    ),
                );
                actions.push(if active {
                    RowAction::post("Deactivate", format!("deactivate:{id}"))
                } else {
                    RowAction::post("Activate", format!("activate:{id}"))
                });
                actions.push(RowAction::post("Delete", format!("delete:{id}")).confirm(
                    "All information related to this record will be deleted. Continue?",
                ));
            }
            Row {
                id: id.to_string(),
                cells: settings
                    .columns
                    .iter()
                    .map(|field| cell(field, r, &edit))
                    .collect(),
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();

    let sections = iblock::section_choices(page, ib.id).await?;
    let mut section_filter = vec![Choice::new("0", "Top level")];
    section_filter.extend(sections.iter().cloned());
    let view = ListView {
        title: format!("{}: elements", ib.name),
        buttons: {
            let mut buttons = Vec::new();
            if ib.can_write() {
                buttons.push(Link::new("Add element", ib.edit_url(None)));
            }
            buttons.push(Link::new(
                "Sections",
                crate::urls::section_list(ib.id, &ib.type_id, None),
            ));
            buttons
        },
        filter: vec![
            Field::new("text", "find_name", "Name").value(q.text("find_name")),
            Field::new("number", "find_id_1", "ID from").value(q.text("find_id_1")),
            Field::new("number", "find_id_2", "ID to").value(q.text("find_id_2")),
            Field::new("select", "find_section", "Section")
                .options(section_filter)
                .value(q.text("find_section"))
                .empty("(any)"),
            Field::new("select", "find_active", "Active")
                .options(vec![Choice::new("Y", "Yes"), Choice::new("N", "No")])
                .value(q.text("find_active"))
                .empty("(any)"),
            Field::new("text", "find_code", "Symbolic code").value(q.text("find_code")),
            Field::new("text", "find_xml_id", "External code").value(q.text("find_xml_id")),
            Field::new("text", "find_tags", "Tags").value(q.text("find_tags")),
        ],
        filter_hidden: vec![
            Choice::new("IBLOCK_ID", ib.id.to_string()),
            Choice::new("type", ib.type_id.clone()),
            Choice::new("lang", "ru"),
        ],
        reset_url: ib.list_url(),
        columns,
        rows,
        actions: if ib.can_write() {
            vec![
                Choice::new("activate", "activate"),
                Choice::new("deactivate", "deactivate"),
                Choice::new("section", "move to section"),
                Choice::new("section_add", "add a section link"),
                Choice::new("code", "generate symbolic code"),
                Choice::new("delete", "delete"),
            ]
        } else {
            Vec::new()
        },
        sections: {
            let mut all = vec![Choice::new("0", "Top level")];
            all.extend(sections);
            all
        },
        pager: Some(Pager::new(number, size, total, |n| {
            url_with(&ib, q, &[("PAGEN_1", n.to_string())])
        })),
        notice: None,
        errors,
        settings: Some(screen.view(&settings)),
    };
    page.list(&view).await
}
