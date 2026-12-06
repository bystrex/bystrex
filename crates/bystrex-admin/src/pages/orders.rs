//! "Store → Orders" (`sale_order.php`, `sale_order_view.php`): the orders list
//! with a filter, one order, and processing — payment and cancellation. The
//! section exists only if the "Shop" module is enabled.

use axum::response::Response;
use bystrex_db::catalog::currency;
use bystrex_db::groups;
use bystrex_db::sale::order_admin::{self, Filter};

use super::currencies::columns;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls::{self, enc};
use crate::view::{Cell, Choice, Field, FormView, Link, ListView, Pager, Row, RowAction, Tab};

/// Permission module, as in 1C-Bitrix: `R` view, `U` process orders, `W` full.
pub(crate) const MODULE: &str = "sale";
const PAGE_SIZE: u64 = 20;

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("sale_order.php"))
}

fn view_url(id: i64) -> String {
    format!("{}?lang=ru&ID={id}", urls::page("sale_order_view.php"))
}

fn query_url(q: &crate::params::Params, replace: &[(&str, String)]) -> String {
    let mut parts: Vec<String> =
        q.0.iter()
            .filter(|(k, _)| !replace.iter().any(|(r, _)| r == k))
            .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
            .collect();
    parts.extend(replace.iter().map(|(k, v)| format!("{k}={}", enc(v))));
    format!("{}?{}", urls::page("sale_order.php"), parts.join("&"))
}

/// The permission letter; `None` of the shop module means there is no section.
async fn require(page: &Page<'_>) -> Result<char, AdminError> {
    if !page.site.project.config.modules.shop {
        return Err(AdminError::NotFound);
    }
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < 'R' {
        return Err(AdminError::Forbidden);
    }
    bystrex_db::sale::ensure(page.db).await?;
    Ok(have)
}

fn yes_no(raw: Option<&str>) -> Option<bool> {
    match raw {
        Some("Y") => Some(true),
        Some("N") => Some(false),
        _ => None,
    }
}

/// Applies a row action `paid:<id>`, `unpaid:<id>`, `cancel:<id>`, `restore:<id>`.
async fn process(page: &Page<'_>, action: &str) -> Result<Option<String>, AdminError> {
    let (verb, id) = action.split_once(':').unwrap_or((action, ""));
    let Ok(id) = id.parse::<i64>() else {
        return Ok(Some("Unknown order.".into()));
    };
    if matches!(verb, "ship" | "track") {
        return super::shipments::process(page, verb, id).await;
    }
    let done = match verb {
        "paid" => order_admin::set_paid(page.db, id, true).await?,
        "unpaid" => order_admin::set_paid(page.db, id, false).await?,
        "cancel" => order_admin::set_canceled(page.db, id, true).await?,
        "restore" => order_admin::set_canceled(page.db, id, false).await?,
        _ => return Ok(Some("Unknown action.".into())),
    };
    if !done {
        return Ok(Some(format!(
            "Order No. {id} was not changed: a paid order cannot be canceled, a canceled one cannot be paid."
        )));
    }
    page.log(
        MODULE,
        &format!("order.{verb}"),
        "order",
        id,
        format!("order {id}: {verb}"),
    )
    .await?;
    Ok(None)
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = require(page).await?;
    let can_process = letter >= 'U';
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !can_process {
            return Err(AdminError::Forbidden);
        }
        match process(page, &page.req.form.text("row_action")).await? {
            None => return Ok(see_other(&list_url())),
            Some(error) => errors.push(error),
        }
    }
    let q = &page.req.query;
    let number = q
        .int("PAGEN_1")
        .and_then(|p| u64::try_from(p).ok())
        .unwrap_or(1)
        .max(1);
    let filter = Filter {
        id: q.int("filter_id"),
        paid: yes_no(q.get("filter_payed")),
        canceled: yes_no(q.get("filter_canceled")),
        buyer: q.text("filter_buyer"),
    };
    let (found, total) = order_admin::list(page.db, &filter, number, PAGE_SIZE).await?;
    let mut rows = Vec::with_capacity(found.len());
    for o in found {
        let url = view_url(o.id);
        let mut actions = vec![RowAction::link("View", url.clone())];
        if can_process {
            if !o.canceled {
                actions.push(if o.paid {
                    RowAction::post("Mark unpaid", format!("unpaid:{}", o.id))
                } else {
                    RowAction::post("Mark paid", format!("paid:{}", o.id))
                });
            }
            if o.delivery_service
                .as_deref()
                .is_some_and(|s| s.starts_with("cdek:"))
            {
                actions.push(if o.delivery_uuid.is_none() {
                    RowAction::post("Send to СДЭК", format!("ship:{}", o.id)).confirm(
                        "Register the parcel with СДЭК? The buyer's name and phone go to СДЭК.",
                    )
                } else {
                    RowAction::post("Update delivery status", format!("track:{}", o.id))
                });
            }
            if !o.paid {
                actions.push(if o.canceled {
                    RowAction::post("Restore", format!("restore:{}", o.id))
                } else {
                    RowAction::post("Cancel", format!("cancel:{}", o.id))
                        .confirm("Cancel the order?")
                });
            }
        }
        rows.push(Row {
            id: o.id.to_string(),
            cells: vec![
                Cell::link(o.id.to_string(), url.clone()),
                Cell::text(o.created_at),
                Cell::text(format!("{} <{}>", o.name, o.email)),
                Cell::text(currency::format_price(page.db, o.price, &o.currency).await?),
                Cell::flag(o.paid),
                Cell::flag(o.canceled),
                Cell::text(o.status),
            ],
            actions,
            edit_url: Some(url),
        });
    }
    let yes_no_options = || vec![Choice::new("Y", "Yes"), Choice::new("N", "No")];
    let view = ListView {
        title: "Orders".into(),
        filter: vec![
            Field::new("text", "filter_id", "Order No.").value(q.text("filter_id")),
            Field::new("text", "filter_buyer", "Buyer")
                .value(q.text("filter_buyer"))
                .hint("name or e-mail"),
            Field::new("select", "filter_payed", "Paid")
                .options(yes_no_options())
                .value(q.text("filter_payed"))
                .empty("(any)"),
            Field::new("select", "filter_canceled", "Canceled")
                .options(yes_no_options())
                .value(q.text("filter_canceled"))
                .empty("(any)"),
        ],
        reset_url: list_url(),
        columns: columns(&["No.", "Date", "Buyer", "Sum", "Paid", "Canceled", "Status"]),
        rows,
        pager: Some(Pager::new(number, PAGE_SIZE, total, |n| {
            query_url(q, &[("PAGEN_1", n.to_string())])
        })),
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}

pub(crate) async fn view(page: &Page<'_>) -> Result<Response, AdminError> {
    require(page).await?;
    let id = page.req.query.int("ID").ok_or(AdminError::NotFound)?;
    let o = order_admin::get(page.db, id)
        .await?
        .ok_or(AdminError::NotFound)?;
    let fmt = |amount: i64| currency::format_price(page.db, amount, &o.currency);
    let mut lines = Vec::with_capacity(o.lines.len() + 1);
    for line in &o.lines {
        lines.push(Field::readonly(
            line.name.clone(),
            format!(
                "{} × {} = {}",
                line.quantity,
                fmt(line.price).await?,
                fmt(line.sum).await?
            ),
        ));
    }
    let mut shipment = Vec::new();
    match &o.delivery {
        Some(d) => {
            shipment.push(Field::readonly("Service", &d.service));
            shipment.push(Field::readonly("Price", fmt(d.price).await?));
            shipment.push(Field::readonly("Term, days", &d.days));
            shipment.push(Field::readonly(
                "Pickup point",
                d.point.as_deref().unwrap_or("—"),
            ));
            let t = bystrex_db::sale::delivery::tracked(page.db, o.id).await?;
            let dash = |v: Option<String>| v.unwrap_or_else(|| "—".to_owned());
            shipment.push(Field::readonly("Postal code", dash(d.zip.clone())));
            shipment.push(Field::readonly("Waybill", dash(t.number)));
            shipment.push(Field::readonly("Delivery status", dash(t.status)));
            lines.push(Field::readonly("Delivery", fmt(d.price).await?));
        }
        None => shipment.push(Field::readonly("Delivery", "none")),
    }
    lines.push(Field::readonly("Total", fmt(o.price).await?));
    let mut payments = Vec::new();
    for p in bystrex_db::sale::payment::of_order(page.db, o.id).await? {
        payments.push(Field::readonly(
            format!("{} {}", p.provider, p.external_id.as_deref().unwrap_or("—")),
            format!("{}: {}", p.status, fmt(p.amount).await?),
        ));
    }
    if payments.is_empty() {
        payments.push(Field::readonly("Payments", "none"));
    }
    let yes = |on: bool| if on { "Yes" } else { "No" };
    let main = vec![
        Field::readonly("Order No.", o.id.to_string()),
        Field::readonly("Date", &o.created_at),
        Field::readonly("Status", &o.status),
        Field::readonly("Paid", yes(o.paid)),
        Field::readonly("Canceled", yes(o.canceled)),
        Field::heading("Buyer"),
        Field::readonly("Name", &o.name),
        Field::readonly("E-mail", &o.email),
        Field::readonly("Phone", &o.phone),
        Field::readonly("Address", &o.address),
        Field::readonly("Comment", &o.comment),
    ];
    let view = FormView {
        title: format!("Order No. {}", o.id),
        tabs: vec![
            Tab::new("order", "Order", main),
            Tab::new("basket", "Products", lines),
            Tab::new("payment", "Payments", payments),
            Tab::new("shipment", "Shipment", shipment),
        ],
        links: vec![Link::new("Orders", list_url())],
        back_url: list_url(),
        readonly: true,
        ..FormView::default()
    };
    page.form(&view).await
}
