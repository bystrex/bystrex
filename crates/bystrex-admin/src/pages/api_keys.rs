//! "Tools → REST API keys" (`rest_keys.php`, `rest_key_edit.php`):
//! keys for `/api/`. A key is shown once when issued; the database holds only
//! the hash. A request with a key gets the owner's group permissions. Permission: main module W.

use axum::response::Response;
use bystrex_db::{api_keys, groups, users};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

const MODULE: &str = "main";

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("rest_keys.php"))
}

fn new_url() -> String {
    format!("{}?lang=ru", urls::page("rest_key_edit.php"))
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    if page.req.is_post() {
        let action = page.req.form.text("row_action");
        let (verb, id) = action.split_once(':').unwrap_or_default();
        let id: i64 = id.parse().map_err(|_| AdminError::NotFound)?;
        let key = api_keys::get(page.db, id)
            .await?
            .ok_or(AdminError::NotFound)?;
        let done = match verb {
            "delete" => api_keys::delete(page.db, id).await?,
            "off" => api_keys::set_active(page.db, id, false).await?,
            "on" => api_keys::set_active(page.db, id, true).await?,
            _ => false,
        };
        if done {
            page.log(
                MODULE,
                &format!("api_key.{verb}"),
                "api_key",
                id,
                &key.prefix,
            )
            .await?;
        }
        return Ok(see_other(&list_url()));
    }
    let rows = api_keys::list(page.db, None)
        .await?
        .into_iter()
        .map(|k| {
            let toggle = if k.active {
                RowAction::post("Revoke", format!("off:{}", k.id))
            } else {
                RowAction::post("Enable", format!("on:{}", k.id))
            };
            Row {
                id: k.id.to_string(),
                cells: vec![
                    Cell::num(k.id),
                    Cell::flag(k.active),
                    Cell::text(format!("{}…", k.prefix)),
                    Cell::text(k.name),
                    Cell::link(
                        &k.login,
                        format!("{}?ID={}", urls::page("user_edit.php"), k.user_id),
                    ),
                    Cell::text(k.created_at),
                    Cell::text(k.last_used_at.unwrap_or_default()),
                ],
                actions: vec![
                    toggle,
                    RowAction::post("Delete", format!("delete:{}", k.id))
                        .confirm("Delete the key? Programs using it will lose access."),
                ],
                edit_url: None,
            }
        })
        .collect();
    let view = ListView {
        title: "REST API keys".into(),
        buttons: vec![Link::new("Issue a key", new_url())],
        columns: [
            "ID",
            "Act.",
            "Key",
            "Purpose",
            "Owner",
            "Issued (UTC)",
            "Used",
        ]
        .iter()
        .map(|t| Column {
            title: (*t).into(),
            sort_url: None,
            sorted: None,
        })
        .collect(),
        rows,
        notice: Some(
            "A request with the key (header Authorization: Bearer <key>) gets the rights of the owner's \
             groups. An infoblock is available at /api/ if REST access is enabled in its settings."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

fn form(name: &str, login: &str, errors: Vec<String>) -> FormView {
    FormView {
        title: "New REST API key".into(),
        tabs: vec![Tab::new(
            "edit1",
            "Key",
            vec![
                Field::new("text", "NAME", "Purpose")
                    .value(name)
                    .hint("for example: mobile app"),
                Field::new("text", "USER_LOGIN", "Owner login")
                    .value(login)
                    .required(true)
                    .hint("the key gets the permissions of this user's groups"),
            ],
        )],
        errors,
        links: vec![Link::new("REST API keys", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    if !page.req.is_post() {
        return page
            .form(&form("", &page.viewer.user.login, Vec::new()))
            .await;
    }
    let name = page.req.form.text("NAME").trim().to_owned();
    let login = page.req.form.text("USER_LOGIN").trim().to_owned();
    let owner = users::credentials(page.db, &login)
        .await?
        .filter(|c| c.active && !c.blocked);
    let Some(owner) = owner else {
        let error = format!("User \"{login}\" does not exist or is not active.");
        return page.form(&form(&name, &login, vec![error])).await;
    };
    let (id, key) = api_keys::issue(page.db, owner.id, &name).await?;
    page.log(MODULE, "api_key.add", "api_key", id, &login)
        .await?;
    // The key is in the POST response, not in the address: it cannot be shown a second time.
    page.form(&FormView {
        title: format!("REST API key #{id}"),
        tabs: vec![Tab::new(
            "edit1",
            "Key",
            vec![
                Field::readonly("Key", key),
                Field::readonly("Owner", login),
                Field::readonly("Purpose", name),
            ],
        )],
        notice: Some("Copy the key now: it is shown only once.".into()),
        links: vec![Link::new("REST API keys", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    })
    .await
}
