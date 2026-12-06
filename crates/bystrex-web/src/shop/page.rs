//! The visitor's basket in page variables: `basket` for the basket blocks and
//! `bitrix_sessid` for forms that change it.

use bystrex_db::catalog::currency;
use bystrex_db::sale::{basket, Basket};
use bystrex_db::{Db, DbError};
use serde_json::{json, Map, Value as Json};

use super::{Visitor, CTX_BASKET, CTX_SESSID};

/// An empty basket: a visitor who has added nothing, and the trial render.
pub(crate) fn empty() -> Json {
    json!({
        "items": [],
        "delayed": [],
        "count": 0,
        "total": 0,
        "total_formatted": "",
        "currency": "",
        "coupons": [],
    })
}

/// Basket rows and totals with prices formatted in the basket currency.
pub(crate) async fn basket_json(db: &Db, b: &Basket) -> Result<Json, DbError> {
    let fmt = |amount: i64| currency::format_price(db, amount, &b.currency);
    let mut items = Vec::new();
    let mut delayed = Vec::new();
    for item in &b.items {
        let price = match item.price {
            Some(p) => fmt(p).await?,
            None => String::new(),
        };
        let sum = match item.sum {
            Some(s) => fmt(s).await?,
            None => String::new(),
        };
        let base = match (item.base_price, item.price) {
            (Some(b), Some(p)) if b != p => fmt(b).await?,
            _ => String::new(),
        };
        let row = json!({
            "base_price_formatted": base,
            "id": item.id,
            "element_id": item.element_id,
            "name": item.name,
            "url": item.url,
            "quantity": item.quantity.to_string(),
            "delay": item.delay,
            "can_buy": item.price.is_some(),
            "price": item.price,
            "price_formatted": price,
            "sum": item.sum,
            "sum_formatted": sum,
        });
        if item.delay {
            delayed.push(row);
        } else {
            items.push(row);
        }
    }
    Ok(json!({
        "items": items,
        "delayed": delayed,
        "count": b.count,
        "total": b.total,
        "total_formatted": fmt(b.total).await?,
        "currency": b.currency,
        "coupons": b.coupons.iter().map(|c| json!({
            "coupon": c.coupon,
            "usable": c.usable,
            "applied": b.applied.contains(&c.coupon),
        })).collect::<Vec<_>>(),
    }))
}

/// Puts `basket` and `bitrix_sessid` into page variables.
/// Also the placed order (`ORDER_ID`) and the state of a refused checkout form.
pub(crate) async fn page_vars(
    db: &Db,
    visitor: &Visitor,
    params: &[(String, String)],
    order_form: Option<Json>,
    config: &bystrex_core::config::Config,
    ctx: &mut Map<String, Json>,
) -> Result<(), DbError> {
    // The status of the last entered coupon: only the known words reach the page.
    if let Some((_, status)) = params.iter().find(|(k, _)| k == "COUPON_STATUS") {
        if ["not_found", "unusable", "too_many"].contains(&status.as_str()) {
            ctx.insert("coupon_status".to_owned(), status.clone().into());
        }
    }
    let payment = &config.payment;
    if let Some(mut order) = super::checkout::placed(db, visitor, params).await? {
        if let (true, Some(id)) = (payment.enabled(), order["id"].as_i64()) {
            if order["paid"] == false && order["canceled"] == false {
                super::pay::sync(db, payment, id).await?;
                if let Some(fresh) = super::checkout::placed(db, visitor, params).await? {
                    order = fresh;
                }
                order["can_pay"] = (order["paid"] == false && order["canceled"] == false).into();
                order["pay_error"] = params
                    .iter()
                    .any(|(k, v)| k == "PAY_STATUS" && v == "error")
                    .into();
            }
        }
        ctx.insert(super::checkout::CTX_ORDER.to_owned(), order);
    }
    if let Some(form) = order_form {
        ctx.insert(super::checkout::CTX_FORM.to_owned(), form);
    }
    let fuser = basket::find_guest(db, &visitor.token_hash()).await?;
    let data = match fuser {
        Some(fuser) => basket_json(db, &basket::get(db, fuser).await?).await?,
        None => empty(),
    };
    // Delivery prices and pickup points for the postal code in the address.
    let zip = params
        .iter()
        .find(|(k, _)| k == "ORDER_PROP_ZIP")
        .and_then(|(_, v)| super::delivery::zip(v));
    if let (Some(fuser), Some(zip)) = (fuser, zip) {
        if data["count"].as_i64().unwrap_or(0) > 0 {
            let options = super::delivery::options(db, &config.delivery, fuser, &zip).await?;
            ctx.insert(super::CTX_DELIVERY.to_owned(), options);
        }
    }
    ctx.insert(CTX_BASKET.to_owned(), data);
    ctx.insert(CTX_SESSID.to_owned(), visitor.sessid().into());
    ctx.insert(
        super::CTX_HAS_DELIVERY.to_owned(),
        config.delivery.cdek.is_some().into(),
    );
    Ok(())
}
