//! "Settings → Tools → Webhooks" (`webhooks.php`, `webhook_edit.php`,
//! `webhook_log.php`): outgoing notifications about orders. The signing secret
//! is shown once when a subscription is created. An address in the internal
//! network is refused unless listed in `[webhooks] allow`. Permission: main module W.

use axum::response::Response;
use bystrex_db::groups;
use bystrex_db::webhooks::{self, delivery, EVENTS};

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

const MODULE: &str = "main";

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("webhooks.php"))
}

fn edit_url(id: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page("webhook_edit.php"));
    id.map_or(base.clone(), |id| format!("{base}&ID={id}"))
}

fn log_url(id: i64) -> String {
    format!("{}?lang=ru&ID={id}", urls::page("webhook_log.php"))
}

fn columns(titles: &[&str]) -> Vec<Column> {
    titles
        .iter()
        .map(|t| Column {
            title: (*t).into(),
            sort_url: None,
            sorted: None,
        })
        .collect()
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    if page.req.is_post() {
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if webhooks::delete(page.db, id).await? {
                page.log(
                    MODULE,
                    "webhook.delete",
                    "webhook",
                    id,
                    format!("webhook {id}"),
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url()));
    }
    let rows = webhooks::list(page.db)
        .await?
        .into_iter()
        .map(|w| Row {
            id: w.id.to_string(),
            cells: vec![
                Cell::num(w.id),
                Cell::flag(w.active),
                Cell::link(&w.url, edit_url(Some(w.id))),
                Cell::text(w.events.replace(',', ", ")),
                Cell::flag(w.full_data),
                Cell::text(w.disabled_reason.unwrap_or_default()),
            ],
            actions: vec![
                RowAction::link("Edit", edit_url(Some(w.id))),
                RowAction::link("Deliveries", log_url(w.id)),
                RowAction::post("Delete", format!("delete:{}", w.id))
                    .confirm("Delete the webhook and its delivery log?"),
            ],
            edit_url: Some(edit_url(Some(w.id))),
        })
        .collect();
    page.list(&ListView {
        title: "Webhooks".into(),
        buttons: vec![Link::new("Add webhook", edit_url(None))],
        columns: columns(&[
            "ID",
            "Act.",
            "Address",
            "Events",
            "Personal data",
            "Turned off because",
        ]),
        rows,
        notice: Some(
            "Each event is sent as a signed POST (header X-Bystrex-Signature: \
             t=<time>,v1=<HMAC-SHA256 of \"t.body\">). A failed delivery is retried \
             for a day, then the webhook is turned off."
                .into(),
        ),
        ..ListView::default()
    })
    .await
}

struct Input {
    url: String,
    events: Vec<String>,
    full: bool,
    active: bool,
}

fn view(id: Option<i64>, i: &Input, errors: Vec<String>, notice: Option<String>) -> FormView {
    let mut fields = vec![
        Field::new("checkbox", "ACTIVE", "Active").checked(i.active),
        Field::new("text", "URL", "Address")
            .value(&i.url)
            .required(true)
            .hint("https:// only"),
        Field::heading("Events"),
    ];
    for (n, event) in EVENTS.iter().enumerate() {
        fields.push(
            Field::new("checkbox", format!("EVENT_{n}"), *event)
                .checked(i.events.iter().any(|e| e == event)),
        );
    }
    fields.push(
        Field::new("checkbox", "FULL_DATA", "Send buyer's personal data")
            .checked(i.full)
            .hint("Name, e-mail and phone leave the site: the receiver must be allowed to process them."),
    );
    let mut links = vec![Link::new("Webhooks", list_url())];
    if let Some(id) = id {
        links.push(Link::new("Deliveries", log_url(id)));
    }
    FormView {
        title: id.map_or("New webhook".into(), |id| format!("Webhook {id}")),
        tabs: vec![Tab::new("edit1", "Webhook", fields)],
        errors,
        notice,
        links,
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    let id = page.req.query.int("ID");
    let current = match id {
        Some(id) => Some(
            webhooks::get(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let input = current.map_or_else(
            || Input {
                url: String::new(),
                events: vec!["order.paid".into()],
                full: false,
                active: true,
            },
            |w| Input {
                events: w.events.split(',').map(str::to_owned).collect(),
                url: w.url,
                full: w.full_data,
                active: w.active,
            },
        );
        let saved = (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".to_owned());
        return page.form(&view(id, &input, Vec::new(), saved)).await;
    }
    let form = &page.req.form;
    let input = Input {
        url: form.text("URL").trim().to_owned(),
        events: EVENTS
            .iter()
            .enumerate()
            .filter(|(n, _)| form.flag(&format!("EVENT_{n}")))
            .map(|(_, e)| (*e).to_owned())
            .collect(),
        full: form.flag("FULL_DATA"),
        active: form.flag("ACTIVE"),
    };
    let mut errors = Vec::new();
    if input.events.is_empty() {
        errors.push("Choose at least one event.".to_owned());
    }
    if input.url.len() > 2000 {
        errors.push("The address is too long.".to_owned());
    } else {
        let allow = &page.site.project.config.webhooks.allow;
        if let Err(error) = bystrex_web::webhooks::check(&input.url, allow).await {
            errors.push(format!("Address: {error}."));
        }
    }
    if !errors.is_empty() {
        return page.form(&view(id, &input, errors, None)).await;
    }
    let events: Vec<&str> = input.events.iter().map(String::as_str).collect();
    let Some(id) = id else {
        let secret = webhooks::new_secret().ok_or(AdminError::NotFound)?;
        let id = webhooks::add(page.db, &input.url, &events, input.full, &secret).await?;
        page.log(MODULE, "webhook.add", "webhook", id, &input.url)
            .await?;
        // The secret is in the POST response only: it cannot be shown again.
        let mut shown = view(Some(id), &input, Vec::new(), None);
        shown.tabs[0]
            .fields
            .insert(0, Field::readonly("Signing secret", secret));
        shown.notice = Some("Copy the signing secret now: it is shown only once.".into());
        return page.form(&shown).await;
    };
    if !webhooks::update(page.db, id, &input.url, &events, input.full, input.active).await? {
        return Err(AdminError::NotFound);
    }
    page.log(MODULE, "webhook.update", "webhook", id, &input.url)
        .await?;
    Ok(see_other(&format!("{}&saved=Y", edit_url(Some(id)))))
}

pub(crate) async fn log(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    let id = page.req.query.int("ID").ok_or(AdminError::NotFound)?;
    let hook = webhooks::get(page.db, id)
        .await?
        .ok_or(AdminError::NotFound)?;
    if page.req.is_post() {
        let action = page.req.form.text("row_action");
        if let Some(d) = action.strip_prefix("retry:").and_then(|i| i.parse().ok()) {
            if delivery::retry(page.db, id, d).await? {
                page.log(
                    MODULE,
                    "webhook.retry",
                    "webhook",
                    id,
                    format!("delivery {d}"),
                )
                .await?;
            }
        }
        return Ok(see_other(&log_url(id)));
    }
    let rows = delivery::log(page.db, id, 100)
        .await?
        .into_iter()
        .map(|d| {
            let mut actions = Vec::new();
            if d.status != "pending" {
                actions.push(RowAction::post("Retry", format!("retry:{}", d.id)));
            }
            Row {
                id: d.id.to_string(),
                cells: vec![
                    Cell::text(d.created_at),
                    Cell::text(d.event),
                    Cell::text(d.status),
                    Cell::num(d.attempts),
                    Cell::text(d.code.map(|c| c.to_string()).unwrap_or_default()),
                    Cell::text(d.response.unwrap_or_default()),
                ],
                actions,
                edit_url: None,
            }
        })
        .collect();
    page.list(&ListView {
        title: format!("Deliveries of webhook {id}"),
        buttons: vec![
            Link::new("Webhooks", list_url()),
            Link::new("Edit", edit_url(Some(id))),
        ],
        columns: columns(&[
            "Created (UTC)",
            "Event",
            "Status",
            "Attempts",
            "Code",
            "Response",
        ]),
        rows,
        notice: hook
            .disabled_reason
            .map(|r| format!("The webhook is off: {r}")),
        ..ListView::default()
    })
    .await
}
