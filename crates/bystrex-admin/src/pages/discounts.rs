//! "Store → Marketing → Basket rules" (`sale_discount.php`,
//! `sale_discount_edit.php`): discounts on the basket, their order and limits.
//! Coupons of a rule are in [`super::coupons`]. The section exists only if the
//! "Shop" module is enabled; changes need the `W` letter of `sale`.

use axum::response::Response;
use bystrex_core::money::{self, Fixed};
use bystrex_db::catalog::currency;
use bystrex_db::groups;
use bystrex_db::sale::discount::{self, Discount};

use super::currencies::columns;
use super::orders::MODULE;
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Choice, Field, FormView, Link, ListView, Row, RowAction, Tab};

pub(crate) const ACTIONS: [(&str, &str); 6] = [
    ("percent", "Discount, %"),
    ("per_unit", "Discount per unit, amount"),
    ("per_set", "Discount on the rows, amount"),
    ("set_price", "Fixed unit price"),
    ("markup", "Markup, %"),
    ("markup_unit", "Markup per unit, amount"),
];

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("sale_discount.php"))
}

fn edit_url(id: Option<i64>) -> String {
    let base = format!("{}?lang=ru", urls::page("sale_discount_edit.php"));
    id.map_or(base.clone(), |id| format!("{base}&ID={id}"))
}

/// `true` means changes are allowed.
pub(crate) async fn require(page: &Page<'_>) -> Result<bool, AdminError> {
    if !page.site.project.config.modules.shop {
        return Err(AdminError::NotFound);
    }
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < 'R' {
        return Err(AdminError::Forbidden);
    }
    bystrex_db::sale::ensure(page.db).await?;
    Ok(have >= groups::FULL_MODULE)
}

fn is_percent(action: &str) -> bool {
    matches!(action, "percent" | "markup")
}

/// The base currency: amounts of rules are in it.
async fn base(page: &Page<'_>) -> Result<String, AdminError> {
    Ok(currency::base(page.db)
        .await?
        .unwrap_or_else(|| "RUB".to_owned()))
}

/// Minor units as a plain decimal for a form field.
fn plain(minor: i64, iso: &str) -> String {
    let digits = money::currency::minor_digits(iso);
    let scale = 10_i64.pow(4_u32.saturating_sub(digits));
    Fixed(minor.saturating_mul(scale)).to_string()
}

fn value_text(d: &Discount, iso: &str) -> String {
    if is_percent(&d.action) {
        format!("{}%", Fixed(d.value))
    } else {
        format!("{} {iso}", plain(d.value, iso))
    }
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page).await?;
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(id) = action.strip_prefix("delete:").and_then(|i| i.parse().ok()) {
            if discount::delete(page.db, id).await? {
                page.log(
                    MODULE,
                    "discount.delete",
                    "discount",
                    id,
                    format!("rule {id}"),
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url()));
    }
    let iso = base(page).await?;
    let rows = discount::list(page.db)
        .await?
        .into_iter()
        .map(|d| {
            let edit = edit_url(Some(d.id));
            let mut actions = vec![
                RowAction::link("Edit", edit.clone()),
                RowAction::link("Coupons", super::coupons::list_url(d.id)),
            ];
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", d.id))
                        .confirm("Delete the rule and its coupons?"),
                );
            }
            let kind = ACTIONS
                .iter()
                .find(|(k, _)| *k == d.action)
                .map_or(d.action.as_str(), |(_, t)| t);
            Row {
                id: d.id.to_string(),
                cells: vec![
                    Cell::num(d.id),
                    Cell::link(&d.name, edit.clone()),
                    Cell::flag(d.active),
                    Cell::text(format!("{kind}: {}", value_text(&d, &iso))),
                    Cell::num(d.priority),
                    Cell::num(d.sort),
                    Cell::flag(d.coupon_only),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let view = ListView {
        title: "Basket rules".into(),
        buttons: if writable {
            vec![Link::new("Add rule", edit_url(None))]
        } else {
            Vec::new()
        },
        columns: columns(&[
            "ID",
            "Name",
            "Active",
            "Action",
            "Priority",
            "Sort",
            "Coupon only",
        ]),
        rows,
        notice: Some(
            "Rules run from the highest priority; within one priority by sort. \
             A rule marked \"stop\" ends the rules of lower priority."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

/// Form values as typed, kept on a refused save.
#[derive(Default)]
struct Input {
    name: String,
    active: bool,
    priority: String,
    sort: String,
    last: bool,
    action: String,
    value: String,
    to_zero: bool,
    max_unit: String,
    min_total: String,
    active_from: String,
    active_to: String,
    coupon_only: bool,
}

fn input_of(d: &Discount, iso: &str) -> Input {
    let opt = |v: Option<i64>| v.map(|m| plain(m, iso)).unwrap_or_default();
    Input {
        name: d.name.clone(),
        active: d.active,
        priority: d.priority.to_string(),
        sort: d.sort.to_string(),
        last: d.last,
        action: d.action.clone(),
        value: if is_percent(&d.action) {
            Fixed(d.value).to_string()
        } else {
            plain(d.value, iso)
        },
        to_zero: d.to_zero,
        max_unit: opt(d.max_unit),
        min_total: opt(d.min_total),
        active_from: d.active_from.clone().unwrap_or_default(),
        active_to: d.active_to.clone().unwrap_or_default(),
        coupon_only: d.coupon_only,
    }
}

/// The rule from the form, or the errors of the fields that do not parse.
fn parse(id: i64, i: &Input, iso: &str) -> Result<Discount, Vec<String>> {
    let mut errors = Vec::new();
    let mut number = |raw: &str, what: &str| match raw.trim().parse::<i64>() {
        Ok(n) => n,
        Err(_) => {
            errors.push(format!("{what}: a whole number is expected."));
            0
        }
    };
    let priority = number(&i.priority, "Priority");
    let sort = number(&i.sort, "Sort");
    let mut amount = |raw: &str, what: &str| {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let v = money::parse_minor(raw, iso);
        if v.is_none() {
            errors.push(format!("{what}: an amount like 1500.00 is expected."));
        }
        v
    };
    let max_unit = amount(&i.max_unit, "Maximum discount per unit");
    let min_total = amount(&i.min_total, "Minimal basket sum");
    let value = if is_percent(&i.action) {
        Fixed::parse(i.value.trim()).map(|f| f.0)
    } else {
        money::parse_minor(i.value.trim(), iso)
    };
    let value = value.unwrap_or_else(|| {
        errors.push("Value: a number is expected.".to_owned());
        0
    });
    let date = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
    let d = Discount {
        id,
        name: i.name.trim().to_owned(),
        active: i.active,
        priority,
        sort,
        last: i.last,
        action: i.action.clone(),
        value,
        to_zero: i.to_zero,
        max_unit,
        min_total,
        active_from: date(&i.active_from),
        active_to: date(&i.active_to),
        coupon_only: i.coupon_only,
    };
    errors.extend(discount::check(&d));
    if errors.is_empty() {
        Ok(d)
    } else {
        Err(errors)
    }
}

fn view(page: &Page<'_>, id: Option<i64>, i: &Input, iso: &str, errors: Vec<String>) -> FormView {
    let choices = ACTIONS.iter().map(|(k, t)| Choice::new(*k, *t)).collect();
    let text = |name: &str, label: &str, value: &str| Field::new("text", name, label).value(value);
    let main = vec![
        Field::new("checkbox", "ACTIVE", "Active").checked(i.active),
        text("NAME", "Name", &i.name).required(true),
        text("ACTIVE_FROM", "Active from", &i.active_from)
            .hint("2026-12-31 or 2026-12-31 23:59:59"),
        text("ACTIVE_TO", "Active to", &i.active_to),
        text("PRIORITY", "Priority", &i.priority),
        text("SORT", "Sort", &i.sort),
        Field::new("checkbox", "LAST_DISCOUNT", "Stop lower priorities").checked(i.last),
        Field::new("checkbox", "COUPON_ONLY", "Only with a coupon").checked(i.coupon_only),
    ];
    let action = vec![
        Field::new("select", "ACTION", "Action")
            .options(choices)
            .value(&i.action),
        text("VALUE", "Value", &i.value)
            .required(true)
            .hint(format!(
                "Percent for % actions, otherwise an amount in {iso}"
            )),
        Field::new("checkbox", "TO_ZERO", "Allow a zero price").checked(i.to_zero),
        text("MAX_UNIT", "Maximum discount per unit", &i.max_unit).hint("Empty: no limit"),
        text("MIN_TOTAL", "Minimal basket sum", &i.min_total).hint("Empty: any sum"),
    ];
    let mut links = vec![Link::new("Basket rules", list_url())];
    if let Some(id) = id {
        links.push(Link::new("Coupons", super::coupons::list_url(id)));
    }
    FormView {
        title: id.map_or("New basket rule".into(), |id| format!("Basket rule {id}")),
        tabs: vec![
            Tab::new("edit1", "Rule", main),
            Tab::new("edit2", "Action", action),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page).await?;
    let iso = base(page).await?;
    let id = page.req.query.int("ID");
    let current = match id {
        Some(id) => Some(
            discount::get(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let input = current.as_ref().map_or_else(
            || Input {
                active: true,
                priority: "1".into(),
                sort: "100".into(),
                action: "percent".into(),
                ..Input::default()
            },
            |d| input_of(d, &iso),
        );
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page.form(&view(page, id, &input, &iso, errors)).await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let input = Input {
        name: form.text("NAME"),
        active: form.flag("ACTIVE"),
        priority: form.text("PRIORITY"),
        sort: form.text("SORT"),
        last: form.flag("LAST_DISCOUNT"),
        action: form.text("ACTION"),
        value: form.text("VALUE"),
        to_zero: form.flag("TO_ZERO"),
        max_unit: form.text("MAX_UNIT"),
        min_total: form.text("MIN_TOTAL"),
        active_from: form.text("ACTIVE_FROM"),
        active_to: form.text("ACTIVE_TO"),
        coupon_only: form.flag("COUPON_ONLY"),
    };
    let rule = match parse(id.unwrap_or(0), &input, &iso) {
        Ok(rule) => rule,
        Err(errors) => return page.form(&view(page, id, &input, &iso, errors)).await,
    };
    let (saved, verb) = match id {
        Some(_) => {
            if !discount::update(page.db, &rule).await? {
                return Err(AdminError::NotFound);
            }
            (rule.id, "discount.update")
        }
        None => (discount::add(page.db, &rule).await?, "discount.add"),
    };
    page.log(MODULE, verb, "discount", saved, &rule.name)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", edit_url(Some(saved)))
    } else {
        list_url()
    };
    Ok(see_other(&to))
}
