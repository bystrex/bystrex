//! "Currencies → Exchange rates" (`currencies_rates.php`, `currency_rate_edit.php`):
//! rates by date. Conversion for a date takes the latest rate not after it.

use axum::response::Response;
use bystrex_db::catalog::currency;
use bystrex_db::catalog::currency_edit;

use super::currencies::{columns, require, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Choice, Field, FormView, Link, ListView, Row, RowAction, Tab};

/// How many rates the list shows: older ones are visible through the currency filter.
const LIMIT: i64 = 500;

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("currencies_rates.php"))
}

fn add_url(code: &str) -> String {
    let base = format!("{}?lang=ru", urls::page("currency_rate_edit.php"));
    if code.is_empty() {
        base
    } else {
        format!("{base}&CURRENCY={}", urls::enc(code))
    }
}

/// A date from the form: `DD.MM.YYYY` or `YYYY-MM-DD` → `YYYY-MM-DD`;
/// [`currency::add_rate`] validates the date.
fn iso_date(raw: &str) -> String {
    let raw = raw.trim();
    match raw.split('.').collect::<Vec<_>>().as_slice() {
        [d, m, y] if d.len() == 2 && m.len() == 2 && y.len() == 4 => format!("{y}-{m}-{d}"),
        _ => raw.to_owned(),
    }
}

/// `YYYY-MM-DD` → `DD.MM.YYYY` for display.
fn ru_date(iso: &str) -> String {
    match iso.split('-').collect::<Vec<_>>().as_slice() {
        [y, m, d] => format!("{d}.{m}.{y}"),
        _ => iso.to_owned(),
    }
}

async fn choices(page: &Page<'_>, with_base: bool) -> Result<Vec<Choice>, AdminError> {
    Ok(currency::list(page.db)
        .await?
        .into_iter()
        .filter(|c| with_base || !c.is_base)
        .map(|c| Choice::new(&c.code, &c.code))
        .collect())
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page).await?;
    let filter = page.req.query.text("filter_currency");
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        let parts: Vec<&str> = action.splitn(4, ':').collect();
        if let ["delete", code, base, date] = parts.as_slice() {
            if currency_edit::delete_rate(page.db, code, base, date).await? {
                let what = format!("{code}/{base} {date}");
                page.log(
                    MODULE,
                    "currency_rate.delete",
                    "currency_rate",
                    &what,
                    &what,
                )
                .await?;
            }
        }
        return Ok(see_other(&list_url()));
    }
    let code = Some(filter.as_str()).filter(|c| currency::valid_code(c));
    let base = currency::base(page.db).await?.unwrap_or_default();
    let rows = currency_edit::rates(page.db, code, LIMIT)
        .await?
        .into_iter()
        .map(|r| {
            let mut actions = Vec::new();
            if writable {
                actions.push(
                    RowAction::post("Delete", format!("delete:{}:{}:{}", r.code, r.base, r.date))
                        .confirm("Delete the rate?"),
                );
            }
            Row {
                id: format!("{}:{}:{}", r.code, r.base, r.date),
                cells: vec![
                    Cell::text(ru_date(&r.date)),
                    Cell::text(&r.code),
                    Cell::num(r.nominal),
                    Cell::text(r.rate().to_string()),
                    Cell::text(if r.base == base {
                        r.base.clone()
                    } else {
                        format!("{}: not applied", r.base)
                    }),
                ],
                actions,
                edit_url: None,
            }
        })
        .collect();
    let mut buttons = vec![Link::new("Currencies", super::currencies::list_url())];
    if writable {
        buttons.insert(0, Link::new("Add rate", add_url(&filter)));
    }
    let view = ListView {
        title: "Currency rates".into(),
        buttons,
        filter: vec![Field::new("select", "filter_currency", "Currency")
            .options(choices(page, false).await?)
            .empty("(all)")
            .value(&filter)],
        filter_hidden: vec![Choice::new("lang", "ru")],
        reset_url: list_url(),
        columns: columns(&["Date", "Currency", "Nominal", "Rate", "To currency"]),
        notice: Some(
            "The rate is set against the base currency. After the base changes, rates to the old one \
             stay in the list but are not used in conversion."
                .into(),
        ),
        rows,
        ..ListView::default()
    };
    page.list(&view).await
}

struct RateInput {
    code: String,
    date: String,
    nominal: String,
    rate: String,
}

async fn view(
    page: &Page<'_>,
    input: &RateInput,
    errors: Vec<String>,
) -> Result<FormView, AdminError> {
    let fields = vec![
        Field::new("select", "CURRENCY", "Currency")
            .options(choices(page, false).await?)
            .value(&input.code)
            .required(true),
        Field::new("text", "DATE_RATE", "Date")
            .value(&input.date)
            .required(true)
            .hint("DD.MM.YYYY"),
        Field::new("text", "RATE_CNT", "Nominal").value(&input.nominal),
        Field::new("text", "RATE", "Rate")
            .value(&input.rate)
            .required(true)
            .hint("How much of the base currency the nominal costs"),
    ];
    Ok(FormView {
        title: "New rate".into(),
        tabs: vec![Tab::new("edit1", "Rate", fields)],
        errors,
        links: vec![Link::new("Currency rates", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    })
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    if !require(page).await? {
        return Err(AdminError::Forbidden);
    }
    if !page.req.is_post() {
        let input = RateInput {
            code: page.req.query.text("CURRENCY"),
            date: String::new(),
            nominal: "1".into(),
            rate: String::new(),
        };
        return page.form(&view(page, &input, Vec::new()).await?).await;
    }
    let form = &page.req.form;
    let input = RateInput {
        code: form.text("CURRENCY"),
        date: form.text("DATE_RATE"),
        nominal: form.text("RATE_CNT"),
        rate: form.text("RATE"),
    };
    let nominal = input.nominal.parse::<i64>().unwrap_or(0);
    let date = iso_date(&input.date);
    if let Err(why) = currency::add_rate(page.db, &input.code, &date, nominal, &input.rate).await? {
        return page.form(&view(page, &input, vec![why]).await?).await;
    }
    let what = format!("{} {date}", input.code);
    page.log(MODULE, "currency_rate.add", "currency_rate", &what, &what)
        .await?;
    Ok(see_other(&format!(
        "{}&filter_currency={}",
        list_url(),
        urls::enc(&input.code)
    )))
}
