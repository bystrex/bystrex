//! "Basket rule → Coupons" (`sale_discount_coupons.php`): the coupons of one
//! rule, a new coupon by its code or a generated one, and deletion.

use axum::response::Response;
use bystrex_db::sale::{coupon, discount};

use super::currencies::columns;
use super::orders::MODULE;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Choice, Field, FormView, Link, ListView, Row, RowAction, Tab};

const KINDS: [(&str, &str); 3] = [
    ("position", "One row of the basket"),
    ("order", "One order"),
    ("multi", "Reusable"),
];

pub(crate) fn list_url(discount: i64) -> String {
    format!(
        "{}?lang=ru&DISCOUNT_ID={discount}",
        urls::page("sale_discount_coupons.php")
    )
}

/// Adds the coupon from the form; `Err` is the reason it was refused.
async fn add(page: &Page<'_>, rule: i64) -> Result<Result<String, String>, AdminError> {
    let form = &page.req.form;
    let kind = form.text("TYPE");
    if !KINDS.iter().any(|(k, _)| *k == kind) {
        return Ok(Err("Unknown coupon type.".into()));
    }
    let max_use = match form.text("MAX_USE").trim() {
        "" => None,
        raw => match raw.parse::<i64>() {
            Ok(n) if n > 0 => Some(n),
            _ => return Ok(Err("Uses: a positive whole number or empty.".into())),
        },
    };
    let raw = form.text("COUPON");
    let code = if raw.trim().is_empty() {
        coupon::generate().ok_or(AdminError::Internal("no random source".into()))?
    } else {
        let plain = |c: &String| {
            c.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        };
        match coupon::normalize(&raw).filter(plain) {
            Some(code) => code,
            None => {
                return Ok(Err(format!(
                    "A code is up to {} Latin letters, digits, \"-\" and \"_\".",
                    coupon::MAX_LEN
                )))
            }
        }
    };
    if discount::coupon_exists(page.db, &code).await? {
        return Ok(Err(format!("Coupon {code} already exists.")));
    }
    discount::add_coupon(page.db, rule, &code, &kind, max_use).await?;
    Ok(Ok(code))
}

fn add_url(discount: i64) -> String {
    format!(
        "{}?lang=ru&DISCOUNT_ID={discount}",
        urls::page("sale_discount_coupon_edit.php")
    )
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = super::discounts::require(page).await?;
    let rule_id = page
        .req
        .query
        .int("DISCOUNT_ID")
        .ok_or(AdminError::NotFound)?;
    let rule = discount::get(page.db, rule_id)
        .await?
        .ok_or(AdminError::NotFound)?;
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if discount::delete_coupon(page.db, rule_id, id).await? {
                page.log(
                    MODULE,
                    "coupon.delete",
                    "coupon",
                    id,
                    format!("rule {rule_id}"),
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url(rule_id)));
    }
    let rows = discount::coupons_of(page.db, rule_id)
        .await?
        .into_iter()
        .map(|c| {
            let kind = KINDS
                .iter()
                .find(|(k, _)| *k == c.kind)
                .map_or(c.kind.as_str(), |(_, t)| t);
            let actions = if writable {
                vec![RowAction::post("Delete", format!("delete:{}", c.id))
                    .confirm("Delete the coupon?")]
            } else {
                Vec::new()
            };
            Row {
                id: c.id.to_string(),
                cells: vec![
                    Cell::text(c.coupon),
                    Cell::text(kind),
                    Cell::flag(c.active),
                    Cell::text(c.max_use.map(|m| m.to_string()).unwrap_or_default()),
                    Cell::num(c.used),
                ],
                actions,
                edit_url: None,
            }
        })
        .collect();
    let mut buttons = vec![Link::new("Basket rules", super::discounts::list_url())];
    if writable {
        buttons.insert(0, Link::new("Add coupon", add_url(rule_id)));
    }
    let view = ListView {
        title: format!("Coupons of \"{}\"", rule.name),
        buttons,
        columns: columns(&["Code", "Type", "Active", "Uses", "Used"]),
        rows,
        ..ListView::default()
    };
    page.list(&view).await
}

/// The new coupon form; the coupon list takes it back on success.
pub(crate) async fn add_page(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = super::discounts::require(page).await?;
    let rule_id = page
        .req
        .query
        .int("DISCOUNT_ID")
        .ok_or(AdminError::NotFound)?;
    let rule = discount::get(page.db, rule_id)
        .await?
        .ok_or(AdminError::NotFound)?;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        match add(page, rule_id).await? {
            Ok(code) => {
                page.log(MODULE, "coupon.add", "coupon", rule_id, code)
                    .await?;
                return Ok(see_other(&list_url(rule_id)));
            }
            Err(why) => errors.push(why),
        }
    } else if !writable {
        errors.push("Insufficient permissions to edit.".into());
    }
    let form = &page.req.form;
    let kind = Some(form.text("TYPE"))
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "order".into());
    let fields = vec![
        Field::readonly("Rule", &rule.name),
        Field::new("text", "COUPON", "Code")
            .value(form.text("COUPON"))
            .hint("Empty: generate a code"),
        Field::new("select", "TYPE", "Type")
            .options(KINDS.iter().map(|(k, t)| Choice::new(*k, *t)).collect())
            .value(kind),
        Field::new("text", "MAX_USE", "Uses")
            .value(form.text("MAX_USE"))
            .hint("Empty: no limit"),
    ];
    let view = FormView {
        title: "New coupon".into(),
        tabs: vec![Tab::new("edit1", "Coupon", fields)],
        errors,
        links: vec![Link::new("Coupons", list_url(rule_id))],
        back_url: list_url(rule_id),
        active_tab: "edit1".into(),
        ..FormView::default()
    };
    page.form(&view).await
}
