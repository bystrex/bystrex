//! Checkout from the `bx:sale.order.ajax` form and the placed order on its page.
//!
//! Fields: `confirmorder=Y`, `ORDER_PROP_NAME`, `ORDER_PROP_EMAIL`,
//! `ORDER_PROP_PHONE`, `ORDER_PROP_ADDRESS`, `ORDER_DESCRIPTION`. A placed order
//! redirects to the same page with `ORDER_ID`, as in Bitrix; the page shows the
//! order only to the visitor who placed it.

use bystrex_db::catalog::currency;
use bystrex_db::sale::{basket, order, Buyer, OrderError};
use bystrex_db::{Db, DbError};
use serde_json::{json, Value as Json};

use super::Visitor;

/// Page variable with the form state after a refused checkout.
pub const CTX_FORM: &str = "order_form";
/// Page variable with the placed order.
pub const CTX_ORDER: &str = "order";

pub(crate) fn is_checkout(pairs: &[(String, String)]) -> bool {
    pairs.iter().any(|(k, v)| k == "confirmorder" && v == "Y")
}

fn field(pairs: &[(String, String)], key: &str) -> String {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn form_state(buyer: &Buyer, zip: &str, error: &OrderError) -> Json {
    json!({
        "error": error.to_string(),
        "values": {
            "zip": zip,
            "name": buyer.name,
            "email": buyer.email,
            "phone": buyer.phone,
            "address": buyer.address,
            "comment": buyer.comment,
        },
    })
}

/// Places the order. `Ok(Ok(url))`: go to the order; `Ok(Err(form))`: show the
/// form again with the error and the entered values.
pub(crate) async fn place(
    db: &Db,
    delivery: &bystrex_core::delivery::DeliveryConfig,
    visitor: &Visitor,
    back: &str,
    pairs: &[(String, String)],
) -> Result<Result<String, Json>, DbError> {
    let buyer = Buyer {
        name: field(pairs, "ORDER_PROP_NAME"),
        email: field(pairs, "ORDER_PROP_EMAIL"),
        phone: field(pairs, "ORDER_PROP_PHONE"),
        address: field(pairs, "ORDER_PROP_ADDRESS"),
        comment: field(pairs, "ORDER_DESCRIPTION"),
    };
    let zip = field(pairs, "ORDER_PROP_ZIP");
    let Some(fuser) = basket::find_guest(db, &visitor.token_hash()).await? else {
        return Ok(Err(form_state(&buyer, &zip, &OrderError::Empty)));
    };
    let chosen = match super::delivery::choose(db, delivery, fuser, pairs).await? {
        Ok(chosen) => chosen,
        Err(error) => return Ok(Err(form_state(&buyer, &zip, &error))),
    };
    Ok(
        match order::place_with(db, fuser, None, &buyer, chosen.as_ref()).await? {
            Ok(id) => Ok(format!("{back}?ORDER_ID={id}")),
            Err(error) => {
                tracing::info!(%error, "order not placed");
                Err(form_state(&buyer, &zip, &error))
            }
        },
    )
}

/// The visitor's order from `ORDER_ID` with formatted sums, if it is theirs.
pub(crate) async fn placed(
    db: &Db,
    visitor: &Visitor,
    params: &[(String, String)],
) -> Result<Option<Json>, DbError> {
    let Some(id) = params
        .iter()
        .find(|(k, _)| k == "ORDER_ID")
        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
    else {
        return Ok(None);
    };
    let Some(fuser) = basket::find_guest(db, &visitor.token_hash()).await? else {
        return Ok(None);
    };
    let Some(o) = order::of_owner(db, fuser, id).await? else {
        return Ok(None);
    };
    let fmt = |amount: i64| currency::format_price(db, amount, &o.currency);
    let mut lines = Vec::with_capacity(o.lines.len());
    for line in &o.lines {
        lines.push(json!({
            "name": line.name,
            "quantity": line.quantity.to_string(),
            "price_formatted": fmt(line.price).await?,
            "sum_formatted": fmt(line.sum).await?,
        }));
    }
    Ok(Some(json!({
        "id": o.id,
        "status": o.status,
        "paid": o.paid,
        "canceled": o.canceled,
        "price_formatted": fmt(o.price).await?,
        "delivery": match &o.delivery {
            Some(d) => json!({
                "service": d.service,
                "point": d.point,
                "days": d.days,
                "price_formatted": fmt(d.price).await?,
            }),
            None => Json::Null,
        },
        "created_at": o.created_at,
        "lines": lines,
    })))
}
