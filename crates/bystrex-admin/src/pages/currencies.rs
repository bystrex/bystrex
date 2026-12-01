//! "Settings → Currencies" (`currencies.php`, `currency_edit.php`): catalog
//! currencies, the default rate and output format. Rates by date are
//! in [`super::currency_rates`]. The section exists only if "Catalog" is enabled.

use axum::response::Response;
use bystrex_core::money::format;
use bystrex_db::catalog::currency::{self, Currency};
use bystrex_db::catalog::currency_edit::{self, CurrencyInput};
use bystrex_db::groups;

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::urls;
use crate::view::{Cell, Column, Field, FormView, Link, ListView, Row, RowAction, Tab};

/// The section's permission module, as in the previous system.
pub(crate) const MODULE: &str = "currency";

pub(crate) fn list_url() -> String {
    format!("{}?lang=ru", urls::page("currencies.php"))
}

fn edit_url(code: Option<&str>) -> String {
    let base = format!("{}?lang=ru", urls::page("currency_edit.php"));
    match code {
        Some(code) => format!("{base}&ID={}", urls::enc(code)),
        None => base,
    }
}

/// Currency permission: `true` means changes are allowed. Without "Catalog" there is no section.
pub(crate) async fn require(page: &Page<'_>) -> Result<bool, AdminError> {
    if !page.site.project.config.modules.catalog {
        return Err(AdminError::NotFound);
    }
    let have = groups::module_letter(page.db, &page.viewer.groups, MODULE).await?;
    if have < 'R' {
        return Err(AdminError::Forbidden);
    }
    Ok(have >= groups::FULL_MODULE)
}

pub(crate) fn columns(titles: &[&str]) -> Vec<Column> {
    titles
        .iter()
        .map(|t| Column {
            title: (*t).into(),
            sort_url: None,
            sorted: None,
        })
        .collect()
}

/// A sample price in the currency format: 1234.5 units.
fn sample(c: &Currency) -> String {
    format::price(12_345_000, 4, &c.format())
}

pub(crate) async fn list(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page).await?;
    let mut errors = Vec::new();
    if page.req.is_post() {
        if !writable {
            return Err(AdminError::Forbidden);
        }
        let action = page.req.form.text("row_action");
        if let Some(code) = action.strip_prefix("delete:") {
            match currency_edit::delete(page.db, code).await? {
                Ok(()) => {
                    page.log(MODULE, "currency.delete", "currency", code, code)
                        .await?;
                    return Ok(see_other(&list_url()));
                }
                Err(why) => errors.push(why),
            }
        } else if let Some(code) = action.strip_prefix("base:") {
            match currency::set_base(page.db, code).await? {
                Ok(()) => {
                    page.log(MODULE, "currency.base", "currency", code, code)
                        .await?;
                    return Ok(see_other(&list_url()));
                }
                Err(why) => errors.push(why),
            }
        }
    }
    let rows = currency::list(page.db)
        .await?
        .into_iter()
        .map(|c| {
            let edit = edit_url(Some(&c.code));
            let mut actions = vec![RowAction::link("Edit", edit.clone())];
            if writable && !c.is_base {
                actions.push(
                    RowAction::post("Make base", format!("base:{}", c.code)).confirm(
                        "Default rates will be recalculated to the new base currency; dated rates to the old one \
                         will stop applying. Continue?",
                    ),
                );
                actions.push(
                    RowAction::post("Delete", format!("delete:{}", c.code))
                        .confirm("Delete the currency and its rates?"),
                );
            }
            let rate = if c.is_base {
                "1".to_owned()
            } else if c.rate_e4 > 0 {
                format!("{} per {}", bystrex_core::money::Fixed(c.rate_e4), c.nominal)
            } else {
                "not set".to_owned()
            };
            Row {
                id: c.code.clone(),
                cells: vec![
                    Cell::link(&c.code, edit.clone()),
                    Cell::flag(c.is_base),
                    Cell::text(rate),
                    Cell::num(c.sort),
                    Cell::text(sample(&c)),
                ],
                actions,
                edit_url: Some(edit),
            }
        })
        .collect();
    let mut buttons = vec![Link::new(
        "Currency rates",
        super::currency_rates::list_url(),
    )];
    if writable {
        buttons.insert(0, Link::new("Add currency", edit_url(None)));
    }
    let view = ListView {
        title: "Currencies".into(),
        buttons,
        columns: columns(&["Code", "Base", "Default rate", "Sort", "Example"]),
        rows,
        errors,
        notice: Some(
            "The rate is how much base currency the nominal costs: 90.50 for 1 USD, 125.00 for 10 CNY. \
             Prices are converted at the rate for the date, or at the default rate if there is none."
                .into(),
        ),
        ..ListView::default()
    };
    page.list(&view).await
}

fn input_of(c: &Currency) -> CurrencyInput {
    CurrencyInput {
        code: c.code.clone(),
        digits: u32::try_from(c.digits).unwrap_or(2),
        nominal: c.nominal,
        rate: if c.rate_e4 > 0 {
            bystrex_core::money::Fixed(c.rate_e4).to_string()
        } else {
            String::new()
        },
        sort: c.sort,
        template: c.template.clone(),
        dec_point: c.dec_point.clone(),
        thousands_sep: c.thousands_sep.clone(),
        decimals: c.decimals.and_then(|d| u32::try_from(d).ok()),
        hide_zero: c.hide_zero,
    }
}

fn view(
    page: &Page<'_>,
    current: Option<&Currency>,
    input: &CurrencyInput,
    errors: Vec<String>,
) -> FormView {
    let base = current.is_some_and(|c| c.is_base);
    let defaults = currency::default_format(if input.code.is_empty() {
        "XXX"
    } else {
        &input.code
    });
    let mut main = Vec::new();
    match current {
        Some(c) => {
            main.push(Field::readonly("Code", &c.code));
            main.push(Field::readonly(
                "Digits in minor units",
                c.digits.to_string(),
            ));
        }
        None => {
            main.push(
                Field::new("text", "CURRENCY", "Code")
                    .value(&input.code)
                    .required(true)
                    .hint("Three Latin letters per ISO 4217: USD, EUR, CNY"),
            );
            main.push(
                Field::new("text", "DIGITS", "Digits in minor units")
                    .value(input.digits.to_string())
                    .hint("2 for the ruble and dollar, 0 for the yen; cannot be changed after creation"),
            );
        }
    }
    if base {
        main.push(Field::readonly("Rate", "Base currency: rate 1"));
    } else {
        main.push(Field::new("text", "AMOUNT_CNT", "Nominal").value(input.nominal.to_string()));
        main.push(
            Field::new("text", "AMOUNT", "Default rate")
                .value(&input.rate)
                .hint("How much of the base currency the nominal costs; empty means no rate"),
        );
    }
    main.push(Field::new("text", "SORT", "Sort").value(input.sort.to_string()));
    let opt = |v: &Option<String>| v.clone().unwrap_or_default();
    let format = vec![
        Field::new("text", "FORMAT_STRING", "Template")
            .value(opt(&input.template))
            .hint(format!(
                "# is the number position; empty means “{}”",
                defaults.template
            )),
        Field::new("text", "DEC_POINT", "Decimal separator")
            .value(opt(&input.dec_point))
            .hint(format!("Empty means “{}”", defaults.dec_point)),
        Field::new("text", "THOUSANDS_SEP", "Thousands separator")
            .value(opt(&input.thousands_sep))
            .hint("Empty means the currency default"),
        Field::new("text", "DECIMALS", "Decimals in output")
            .value(input.decimals.map(|d| d.to_string()).unwrap_or_default())
            .hint("Empty means 2"),
        Field::new("checkbox", "HIDE_ZERO", "Hide zero minor units")
            .checked(input.hide_zero.unwrap_or(false)),
    ];
    FormView {
        title: match current {
            Some(c) => format!("Currency {}", c.code),
            None => "New currency".into(),
        },
        tabs: vec![
            Tab::new("edit1", "Currency", main),
            Tab::new("edit2", "Format", format),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Currencies", list_url())],
        back_url: list_url(),
        active_tab: "edit1".into(),
        ..FormView::default()
    }
}

/// A format field: empty means the default format. Separators are not trimmed:
/// a space is a separator too.
fn format_field(page: &Page<'_>, key: &str, trim: bool) -> Option<String> {
    let raw = page.req.form.get(key).unwrap_or_default();
    let value = if trim { raw.trim() } else { raw };
    Some(value.to_owned()).filter(|v| !v.is_empty())
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page).await?;
    let code = page.req.query.get("ID").map(str::to_owned);
    let current = match &code {
        Some(code) => Some(
            currency::get(page.db, code)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let input = current.as_ref().map_or(
            CurrencyInput {
                digits: 2,
                nominal: 1,
                sort: 100,
                ..CurrencyInput::default()
            },
            input_of,
        );
        let mut errors = Vec::new();
        if !writable {
            errors.push("Insufficient permissions to edit.".into());
        }
        return page
            .form(&view(page, current.as_ref(), &input, errors))
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let number = |key: &str, default: i64| form.int(key).unwrap_or(default);
    let input = CurrencyInput {
        code: match &current {
            Some(c) => c.code.clone(),
            None => form.text("CURRENCY").to_ascii_uppercase(),
        },
        digits: u32::try_from(number("DIGITS", 2)).unwrap_or(u32::MAX),
        nominal: number("AMOUNT_CNT", 1),
        rate: form.text("AMOUNT"),
        sort: number("SORT", 100),
        template: format_field(page, "FORMAT_STRING", true),
        dec_point: format_field(page, "DEC_POINT", false),
        thousands_sep: format_field(page, "THOUSANDS_SEP", false),
        decimals: format_field(page, "DECIMALS", true)
            .map(|d| d.parse::<u32>().unwrap_or(u32::MAX)),
        hide_zero: Some(form.flag("HIDE_ZERO")),
    };
    if let Err(errors) = currency_edit::save(page.db, &input, current.is_none()).await? {
        return page
            .form(&view(page, current.as_ref(), &input, errors))
            .await;
    }
    let action = if current.is_some() {
        "currency.update"
    } else {
        "currency.add"
    };
    page.log(MODULE, action, "currency", &input.code, &input.code)
        .await?;
    let to = if form.has("apply") {
        format!("{}&saved=Y", edit_url(Some(&input.code)))
    } else {
        list_url()
    };
    Ok(see_other(&to))
}
