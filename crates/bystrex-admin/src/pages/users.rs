//! User list.

use axum::response::Response;
use bystrex_db::users::{self, UserInput, UserQuery};
use bystrex_db::{groups, sessions};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Choice, Column, Field, Link, ListView, Pager, Row, RowAction};

const COLUMNS: &[(&str, &str)] = &[
    ("Login", "login"),
    ("Active", "active"),
    ("Modified", "updated_at"),
    ("Name", "name"),
    ("Last name", "last_name"),
    ("E-Mail", "email"),
    ("Last sign-in", "last_login"),
    ("ID", "id"),
];

fn list_url(q: &crate::params::Params, replace: &[(&str, String)]) -> String {
    let mut parts: Vec<String> =
        q.0.iter()
            .filter(|(k, _)| !replace.iter().any(|(r, _)| r == k))
            .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
            .collect();
    parts.extend(replace.iter().map(|(k, v)| format!("{k}={}", enc(v))));
    format!("{}?{}", urls::page("user_admin.php"), parts.join("&"))
}

async fn apply(page: &Page<'_>) -> Result<Vec<String>, AdminError> {
    let form = &page.req.form;
    let (action, ids): (String, Vec<i64>) = match form.get("row_action") {
        Some(row) => {
            let (action, id) = row.split_once(':').unwrap_or((row, ""));
            (action.to_owned(), id.parse().ok().into_iter().collect())
        }
        None => (
            form.text("action"),
            form.all("ID")
                .iter()
                .filter_map(|v| v.parse().ok())
                .collect(),
        ),
    };
    let mut errors = Vec::new();
    for id in ids {
        if id == page.viewer.user.id && action != "activate" {
            errors.push("You cannot deactivate or delete your own account.".into());
            continue;
        }
        let Some(user) = users::by_id(page.db, id).await? else {
            continue;
        };
        match action.as_str() {
            "activate" | "deactivate" => {
                let input = UserInput {
                    login: user.login.clone(),
                    email: user.email.clone(),
                    name: user.name.clone(),
                    last_name: user.last_name.clone(),
                    second_name: user.second_name.clone(),
                    active: action == "activate",
                    blocked: user.blocked,
                };
                users::save(page.db, Some(id), &input, None).await?;
                if action == "deactivate" {
                    sessions::delete_for_user(page.db, id).await?;
                }
                page.log("main", "user.update", "user", id, &action).await?;
            }
            "delete" => {
                users::delete(page.db, id).await?;
                page.log("main", "user.delete", "user", id, &user.login)
                    .await?;
            }
            _ => {}
        }
    }
    Ok(errors)
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = page.require_main('R').await?;
    let writable = letter >= groups::FULL_MODULE;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        errors = apply(page).await?;
        if errors.is_empty() {
            return Ok(see_other(&page.req.url()));
        }
    }
    let q = &page.req.query;
    let by = q.get("by").unwrap_or("id").to_lowercase();
    let by = COLUMNS
        .iter()
        .map(|(_, c)| *c)
        .find(|c| *c == by)
        .unwrap_or("id");
    let desc = q
        .get("order")
        .is_some_and(|o| o.eq_ignore_ascii_case("desc"));
    let number = q
        .int("PAGEN_1")
        .and_then(|p| u64::try_from(p).ok())
        .unwrap_or(1)
        .max(1);
    let size = 20;
    let query = UserQuery {
        search: q.text("find"),
        active: match q.get("find_active") {
            Some("Y") => Some(true),
            Some("N") => Some(false),
            _ => None,
        },
        group: q.int("find_group"),
        order: (by.to_owned(), desc),
        page: number,
        page_size: size,
    };
    let (found, total) = users::list(page.db, &query).await?;
    let rows = found
        .into_iter()
        .map(|u| {
            let edit = format!("{}?ID={}", urls::page("user_edit.php"), u.id);
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable && u.id != page.viewer.user.id {
                actions.push(if u.active {
                    RowAction::post("Deactivate", format!("deactivate:{}", u.id))
                } else {
                    RowAction::post("Activate", format!("activate:{}", u.id))
                });
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", u.id))
                        .confirm("Delete the user? This cannot be undone."),
                );
            }
            Row {
                id: u.id.to_string(),
                cells: vec![
                    Cell::link(u.login, edit.clone()),
                    Cell::flag(u.active),
                    Cell::text(u.updated_at),
                    Cell::text(u.name),
                    Cell::text(u.last_name),
                    Cell::text(u.email),
                    Cell::text(u.last_login.unwrap_or_default()),
                    Cell::num(u.id),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let columns = COLUMNS
        .iter()
        .map(|(title, field)| {
            let sorted = (*field == by).then_some(if desc { "desc" } else { "asc" });
            let next = if sorted == Some("asc") { "desc" } else { "asc" };
            Column {
                title: (*title).into(),
                sort_url: Some(list_url(
                    q,
                    &[("by", (*field).into()), ("order", next.into())],
                )),
                sorted,
            }
        })
        .collect();
    let group_options = groups::list(page.db)
        .await?
        .into_iter()
        .map(|g| Choice::new(g.id.to_string(), g.name))
        .collect();
    let view = ListView {
        title: "Users".into(),
        buttons: if writable {
            vec![Link::new("Add user", urls::page("user_edit.php"))]
        } else {
            Vec::new()
        },
        filter: vec![
            Field::new("text", "find", "Find")
                .value(q.text("find"))
                .hint("login, e-mail, first or last name"),
            Field::new("select", "find_active", "Active")
                .options(vec![Choice::new("Y", "Yes"), Choice::new("N", "No")])
                .value(q.text("find_active"))
                .empty("(any)"),
            Field::new("select", "find_group", "Group")
                .options(group_options)
                .value(q.text("find_group"))
                .empty("(any)"),
        ],
        reset_url: urls::page("user_admin.php"),
        columns,
        rows,
        actions: if writable {
            vec![
                Choice::new("activate", "activate"),
                Choice::new("deactivate", "deactivate"),
                Choice::new("delete", "delete"),
            ]
        } else {
            Vec::new()
        },
        pager: Some(Pager::new(number, size, total, |n| {
            list_url(q, &[("PAGEN_1", n.to_string())])
        })),
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
