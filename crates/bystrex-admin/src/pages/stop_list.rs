//! "Proactive protection → Stop list" (`security_stoplist.php`,
//! `security_stoplist_edit.php`): addresses and subnets blocked from the site and the admin.

use axum::response::Response;
use bystrex_db::stop_list::{self, Rule, RuleInput};
use bystrex_db::{groups, DbError};
use bystrex_web::security::MODULE;

use super::security::require;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("security_stoplist.php"))
}

fn edit_url(id: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page("security_stoplist_edit.php"));
    match id {
        Some(id) => format!("{base}&ID={id}"),
        None => base,
    }
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'T').await? >= groups::FULL_MODULE;
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if let Some(rule) = stop_list::get(page.db, id).await? {
                stop_list::delete(page.db, id).await?;
                page.admin.app.reload_stop_list().await;
                page.log(MODULE, "stop_list.delete", "stop_list", id, &rule.net)
                    .await?;
            }
        }
        return Ok(see_other(&list_url()));
    }
    let rows = stop_list::list(page.db)
        .await?
        .into_iter()
        .map(|r| {
            let edit = edit_url(Some(r.id));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", r.id))
                        .confirm("Delete the rule?"),
                );
            }
            Row {
                id: r.id.to_string(),
                cells: vec![
                    Cell::link(r.id.to_string(), edit.clone()),
                    Cell::flag(r.active),
                    Cell::link(&r.net, edit.clone()),
                    Cell::text(r.active_to.unwrap_or_else(|| "indefinitely".into())),
                    Cell::text(r.note),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Stop list".into(),
        buttons: if writable {
            vec![Link::new("Add rule", edit_url(None))]
        } else {
            Vec::new()
        },
        columns: ["ID", "Act.", "Address or subnet", "Valid until", "Note"]
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        notice: Some(
            "Requests from these addresses get a 403 response, both on the site and in the admin."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

fn view(page: &Page<'_>, id: Option<i64>, input: &RuleInput, errors: Vec<String>) -> FormView {
    let fields = vec![
        Field::new("checkbox", "ACTIVE", "Active").checked(input.active),
        Field::new("text", "NET", "Address or subnet")
            .value(&input.net)
            .required(true)
            .hint("203.0.113.7, 203.0.113.0/24 or 2001:db8::/32"),
        Field::new("text", "ACTIVE_TO", "Valid until")
            .value(input.active_to.clone().unwrap_or_default())
            .hint("YYYY-MM-DD HH:MM:SS in site time; empty means indefinitely"),
        Field::new("textarea", "NOTE", "Note").value(&input.note),
    ];
    FormView {
        title: match id {
            Some(id) => format!("Stop list rule #{id}"),
            None => "New stop list rule".into(),
        },
        tabs: vec![Tab::new("edit1", "Rule", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Stop list", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'T').await? >= groups::FULL_MODULE;
    let id = page.req.query.int("ID");
    let current: Option<Rule> = match id {
        Some(id) => Some(
            stop_list::get(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let input = current.map_or(
            RuleInput {
                active: true,
                ..RuleInput::default()
            },
            |r| RuleInput {
                net: r.net,
                active: r.active,
                active_to: r.active_to,
                note: r.note,
            },
        );
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page.form(&view(page, id, &input, errors)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let input = RuleInput {
        net: form.text("NET").trim().to_owned(),
        active: form.flag("ACTIVE"),
        active_to: Some(form.text("ACTIVE_TO").trim().to_owned()).filter(|t| !t.is_empty()),
        note: form.text("NOTE").trim().to_owned(),
    };
    // Your own address in an active rule would lock you out of the admin.
    let own = page
        .req
        .client
        .zip(bystrex_core::security::IpNet::parse(&input.net));
    if input.active && own.is_some_and(|(ip, net)| net.contains(ip)) && !form.flag("CONFIRM_SELF") {
        let mut errors = vec![format!(
            "The rule will block you too: your address is {}. Check \"Block my address too\" if this is intended.",
            page.req.client.map(|ip| ip.to_string()).unwrap_or_default()
        )];
        errors.dedup();
        let mut shown = view(page, id, &input, errors);
        if let Some(tab) = shown.tabs.first_mut() {
            tab.fields.push(Field::new(
                "checkbox",
                "CONFIRM_SELF",
                "Block my address too",
            ));
        }
        return page.form(&shown).await;
    }
    let saved = match stop_list::save(page.db, id, &input).await {
        Ok(saved) => saved,
        Err(DbError::InvalidArgument(message)) => {
            return page.form(&view(page, id, &input, vec![message])).await;
        }
        Err(other) => return Err(other.into()),
    };
    page.admin.app.reload_stop_list().await;
    let action = if id.is_some() {
        "stop_list.update"
    } else {
        "stop_list.add"
    };
    page.log(MODULE, action, "stop_list", saved, &input.net)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", edit_url(Some(saved)))
    } else {
        list_url()
    };
    Ok(see_other(&to))
}
