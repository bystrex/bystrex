//! Basket actions from storefront forms, with Bitrix field names:
//!
//! - `action=ADD2BASKET` or `action=BUY`, `id`, `quantity` — add a product; `BUY`
//!   then opens the basket page;
//! - `BasketRefresh` with `QUANTITY_<row>`, `DELETE_<row>=Y`, `DELAY_<row>=Y|N` —
//!   the basket form of `sale.basket.basket`.
//!
//! Only a POST with the visitor's `sessid` from a page of this site changes the
//! basket; the answer is a 303 redirect to a page of this site.

use std::net::IpAddr;

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use bystrex_core::money::Fixed;
use bystrex_db::sale::{basket, coupon};

use super::{Visitor, SESSID};
use crate::error_page;
use crate::state::AppState;

/// The basket page `BUY` goes to, as in the Bitrix store solution.
pub const BASKET_URL: &str = "/personal/cart/";
/// The checkout page the basket links to, as in the Bitrix store solution.
pub const ORDER_URL: &str = "/personal/order/make/";
/// Form fields handled in one request at most.
const MAX_FIELDS: usize = 3 * basket::MAX_LINES as usize + 16;

fn value<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn is_basket_action(pairs: &[(String, String)]) -> bool {
    matches!(value(pairs, "action"), Some("ADD2BASKET" | "BUY"))
        || value(pairs, "BasketRefresh").is_some()
        || super::checkout::is_checkout(pairs)
        || super::pay::is_pay(pairs)
}

/// Form fields, if the request is a basket action.
pub(crate) fn posted(headers: &HeaderMap, body: &[u8]) -> Option<Vec<(String, String)>> {
    let urlencoded = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/x-www-form-urlencoded"));
    if !urlencoded {
        return None;
    }
    let pairs = crate::router::query_params(Some(&String::from_utf8_lossy(body)));
    is_basket_action(&pairs).then_some(pairs)
}

/// The status of an entered coupon in the address: a fixed word, not the code.
pub(crate) fn status_code(status: coupon::Status) -> &'static str {
    match status {
        coupon::Status::NotFound => "not_found",
        coupon::Status::Added => "added",
        coupon::Status::Unusable => "unusable",
        coupon::Status::TooMany => "too_many",
    }
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn see_other(to: &str) -> Response {
    let mut response = error_page::plain(StatusCode::SEE_OTHER);
    if let Ok(value) = to.parse() {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
}

fn quantity(raw: Option<&str>) -> Option<Fixed> {
    match raw.map(str::trim) {
        None | Some("") => Some(Fixed::ONE),
        Some(raw) => Fixed::parse(raw),
    }
}

/// Handles a basket action or checkout on page `path`. `Err`: checkout was
/// refused, the page shows the form again with this state.
pub(crate) async fn handle(
    state: &AppState,
    path: &str,
    headers: &HeaderMap,
    ip: Option<IpAddr>,
    visitor: Option<&Visitor>,
    pairs: &[(String, String)],
) -> Result<Response, serde_json::Value> {
    let refuse = |reason: &'static str| Ok(error_page::message(StatusCode::FORBIDDEN, reason));
    if crate::forms::foreign_origin(headers) {
        if let Some(ip) = ip {
            state
                .intrusion(
                    ip,
                    "basket.origin",
                    "a basket form was sent from another site",
                )
                .await;
        }
        return refuse("The form was sent from another site.");
    }
    let Some(visitor) = visitor else {
        return refuse("The shop is not enabled.");
    };
    let sent = value(pairs, SESSID).unwrap_or_default();
    if !same(sent, &visitor.sessid()) {
        return refuse("The page is out of date: reload it and try again.");
    }
    if pairs.len() > MAX_FIELDS {
        return Ok(error_page::message(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Too many fields.",
        ));
    }
    let db = state.db();
    let back = bystrex_core::urlmask::same_site_path(path);
    if super::pay::is_pay(pairs) {
        return Ok(
            match super::pay::start(state, visitor, &back, pairs).await {
                Ok(response) => response,
                Err(error) => {
                    tracing::error!(%error, "payment start");
                    error_page::plain(StatusCode::INTERNAL_SERVER_ERROR)
                }
            },
        );
    }
    if super::checkout::is_checkout(pairs) {
        return match super::checkout::place(
            db,
            &state.site().await.project.config.delivery,
            visitor,
            &back,
            pairs,
        )
        .await
        {
            Ok(Ok(to)) => Ok(see_other(&to)),
            Ok(Err(form)) => Err(form),
            Err(error) => {
                tracing::error!(%error, "checkout");
                Ok(error_page::plain(StatusCode::INTERNAL_SERVER_ERROR))
            }
        };
    }
    let result = async {
        let fuser = basket::guest(db, &visitor.token_hash()).await?;
        if let Some(action) = value(pairs, "action") {
            let id = value(pairs, "id").and_then(|v| v.trim().parse::<i64>().ok());
            let (Some(id), Some(q)) = (id, quantity(value(pairs, "quantity"))) else {
                return Ok(back.clone());
            };
            if let Err(error) = basket::add(db, fuser, id, q, "").await? {
                tracing::info!(%error, id, "product not added to the basket");
                return Ok(back.clone());
            }
            return Ok(if action == "BUY" {
                BASKET_URL.to_owned()
            } else {
                back.clone()
            });
        }
        let mut to = back.clone();
        if let Some(code) = value(pairs, "coupon").filter(|c| !c.trim().is_empty()) {
            let status = coupon::enter(db, fuser, code).await?;
            if status != coupon::Status::Added {
                to = format!("{back}?COUPON_STATUS={}", status_code(status));
            }
        }
        if let Some(code) = value(pairs, "delete_coupon") {
            coupon::remove(db, fuser, code).await?;
        }
        for (key, raw) in pairs {
            let row = |prefix: &str| key.strip_prefix(prefix).and_then(|r| r.parse::<i64>().ok());
            if let Some(row) = row("DELETE_") {
                if raw == "Y" {
                    basket::remove(db, fuser, row).await?;
                }
            } else if let Some(row) = row("DELAY_") {
                basket::set_delay(db, fuser, row, raw == "Y").await?;
            } else if let Some(row) = row("QUANTITY_") {
                if let Some(q) = Fixed::parse(raw) {
                    basket::set_quantity(db, fuser, row, q).await?;
                }
            }
        }
        Ok::<_, bystrex_db::DbError>(to)
    }
    .await;
    Ok(match result {
        Ok(to) => see_other(&to),
        Err(error) => {
            tracing::error!(%error, "basket action");
            error_page::plain(StatusCode::INTERNAL_SERVER_ERROR)
        }
    })
}
