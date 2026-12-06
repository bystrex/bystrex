//! Delivery at checkout: СДЭК to a pickup point or to the door. The visitor
//! gives a postal code (`ORDER_PROP_ZIP`), the page shows the prices and the
//! pickup points, the form sends `DELIVERY_ID` (`cdek:136`) and `CDEK_POINT`.
//! At placing the shop asks СДЭК again: the price never comes from the form,
//! and the point must be one СДЭК lists for that postal code.

use bystrex_commerce::cdek::{Cdek, Location, Package};
use bystrex_core::delivery::{CdekConfig, DeliveryConfig};
use bystrex_db::catalog::currency;
use bystrex_db::sale::delivery::{self, Chosen};
use bystrex_db::sale::OrderError;
use bystrex_db::{Db, DbError};
use serde_json::{json, Value as Json};

pub(crate) fn client(config: &CdekConfig) -> Option<Cdek> {
    let secret = config.secret()?;
    let api = config.api.as_deref().unwrap_or(bystrex_commerce::cdek::API);
    Cdek::with_api(&config.account, &secret, api).ok()
}

/// A Russian postal code: six digits.
pub(crate) fn zip(raw: &str) -> Option<String> {
    let raw = raw.trim();
    (raw.len() == 6 && raw.bytes().all(|b| b.is_ascii_digit())).then(|| raw.to_owned())
}

/// Offered tariffs: (form id, tariff, needs a point, title).
fn tariffs(config: &CdekConfig) -> Vec<(String, u32, bool, &'static str)> {
    let mut list = Vec::new();
    if let Some(t) = config.to_point {
        list.push((format!("cdek:{t}"), t, true, "СДЭК to a pickup point"));
    }
    if let Some(t) = config.to_door {
        list.push((format!("cdek:{t}"), t, false, "СДЭК courier to the door"));
    }
    list
}

async fn package(db: &Db, config: &CdekConfig, fuser: i64) -> Result<Option<Package>, DbError> {
    Ok(delivery::parcel(db, fuser, config.default_weight)
        .await?
        .map(|p| Package {
            weight: p.weight,
            length: p.length,
            width: p.width,
            height: p.height,
        }))
}

/// Delivery options and pickup points for the checkout page.
pub(crate) async fn options(
    db: &Db,
    config: &DeliveryConfig,
    fuser: i64,
    zip: &str,
) -> Result<Json, DbError> {
    let (Some(cdek_config), Some(cdek)) =
        (config.cdek.as_ref(), config.cdek.as_ref().and_then(client))
    else {
        return Ok(Json::Null);
    };
    let Some(parcel) = package(db, cdek_config, fuser).await? else {
        return Ok(Json::Null);
    };
    let from = Location::Postal(cdek_config.from_postal.clone());
    let to = Location::Postal(zip.to_owned());
    let mut offers = Vec::new();
    let mut need_points = false;
    for (id, tariff, point, title) in tariffs(cdek_config) {
        match cdek.quote(tariff, &from, &to, &[parcel]).await {
            Ok(q) => {
                need_points |= point;
                offers.push(json!({
                    "id": id, "title": title, "needs_point": point,
                    "price_formatted": currency::format_price(db, q.price, &q.currency).await?,
                    "days": days(q.days_min, q.days_max),
                }));
            }
            Err(error) => tracing::info!(%error, tariff, "СДЭК quote"),
        }
    }
    let points = if need_points {
        match cdek.points(&to).await {
            Ok(points) => serde_json::to_value(points).unwrap_or(Json::Null),
            Err(error) => {
                tracing::info!(%error, "СДЭК points");
                Json::Null
            }
        }
    } else {
        Json::Null
    };
    Ok(json!({"zip": zip, "offers": offers, "points": points}))
}

fn days(min: u32, max: u32) -> String {
    if min == max {
        min.to_string()
    } else {
        format!("{min}–{max}")
    }
}

/// The delivery the visitor chose, calculated by the shop. `Ok(None)`: the
/// shop has no delivery services.
pub(crate) async fn choose(
    db: &Db,
    config: &DeliveryConfig,
    fuser: i64,
    pairs: &[(String, String)],
) -> Result<Result<Option<Chosen>, OrderError>, DbError> {
    let Some(cdek_config) = config.cdek.as_ref() else {
        return Ok(Ok(None));
    };
    let refuse = |why: &str| Ok(Err(OrderError::Delivery(why.to_owned())));
    let field = |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    };
    let Some((_, tariff, needs_point, _)) = tariffs(cdek_config)
        .into_iter()
        .find(|(id, ..)| id == field("DELIVERY_ID"))
    else {
        return refuse("choose a delivery");
    };
    let Some(zip) = zip(field("ORDER_PROP_ZIP")) else {
        return refuse("a six-digit postal code is required");
    };
    let Some(cdek) = client(cdek_config) else {
        tracing::error!("СДЭК: no secret in the environment");
        return refuse("the service is not available");
    };
    let Some(parcel) = package(db, cdek_config, fuser).await? else {
        return Ok(Err(OrderError::Empty));
    };
    let to = Location::Postal(zip.clone());
    let point = if needs_point {
        let code = field("CDEK_POINT");
        match cdek.points(&to).await {
            Ok(points) if points.iter().any(|p| p.code == code) => Some(code.to_owned()),
            Ok(_) => return refuse("choose a pickup point"),
            Err(error) => {
                tracing::info!(%error, "СДЭК points");
                return refuse("the service is not available");
            }
        }
    } else {
        None
    };
    let from = Location::Postal(cdek_config.from_postal.clone());
    match cdek.quote(tariff, &from, &to, &[parcel]).await {
        Ok(q) => Ok(Ok(Some(Chosen {
            service: format!("cdek:{tariff}"),
            price: q.price,
            currency: q.currency,
            point,
            zip: Some(zip),
            days: days(q.days_min, q.days_max),
        }))),
        Err(error) => {
            tracing::info!(%error, "СДЭК quote");
            refuse("the service is not available")
        }
    }
}
