//! СДЭК parcels from the orders list: "Send to СДЭК" registers the parcel of
//! an order with СДЭК delivery, "Update delivery status" reads its waybill
//! number and status. The recipient's name and phone go to СДЭК with the
//! parcel: the courier needs them. Permission: `U` of the shop module.

use bystrex_commerce::cdek::{Cdek, Destination, Origin, Package, Shipment, ShipmentItem};
use bystrex_core::delivery::CdekConfig;
use bystrex_core::money::Fixed;
use bystrex_db::sale::{delivery, order_admin};

use super::orders::MODULE;
use super::Page;
use crate::error::AdminError;

fn client(config: &CdekConfig) -> Result<Cdek, String> {
    let secret = config.secret().ok_or_else(|| {
        format!(
            "СДЭК: the secret is not in the {} variable.",
            config.secret_env
        )
    })?;
    let api = config.api.as_deref().unwrap_or(bystrex_commerce::cdek::API);
    Cdek::with_api(&config.account, &secret, api).map_err(|e| e.to_string())
}

fn to_u32(n: i64) -> u32 {
    u32::try_from(n.max(0)).unwrap_or(u32::MAX)
}

/// `ship:<id>` or `track:<id>`; `Some(message)` is an error for the list.
pub(super) async fn process(
    page: &Page<'_>,
    verb: &str,
    id: i64,
) -> Result<Option<String>, AdminError> {
    let Some(config) = page.site.project.config.delivery.cdek.as_ref() else {
        return Ok(Some("СДЭК is not set up.".into()));
    };
    let Some(order) = order_admin::get(page.db, id).await? else {
        return Ok(Some("Unknown order.".into()));
    };
    let Some(chosen) = order
        .delivery
        .as_ref()
        .filter(|d| d.service.starts_with("cdek:"))
    else {
        return Ok(Some(format!("Order No. {id} has no СДЭК delivery.")));
    };
    let cdek = match client(config) {
        Ok(cdek) => cdek,
        Err(error) => return Ok(Some(error)),
    };
    let tracked = delivery::tracked(page.db, id).await?;
    if verb == "track" {
        let Some(uuid) = tracked.uuid else {
            return Ok(Some(format!("Order No. {id} has not been sent to СДЭК.")));
        };
        return Ok(match cdek.order_status(&uuid).await {
            Ok(t) => {
                delivery::set_tracking(page.db, id, t.number.as_deref(), t.status.as_deref())
                    .await?;
                None
            }
            Err(error) => Some(format!("СДЭК: {error}")),
        });
    }
    if tracked.uuid.is_some() {
        return Ok(Some(format!("Order No. {id} is already sent to СДЭК.")));
    }
    if order.canceled {
        return Ok(Some(format!("Order No. {id} is canceled.")));
    }
    let tariff = chosen
        .service
        .trim_start_matches("cdek:")
        .parse()
        .unwrap_or(0);
    let from = match (&config.shipment_point, &config.from_address) {
        (Some(point), _) => Origin::Point(point.clone()),
        (None, Some(address)) => Origin::Address {
            postal: config.from_postal.clone(),
            address: address.clone(),
        },
        (None, None) => return Ok(Some("СДЭК: set shipment_point or from_address.".into())),
    };
    let to = match &chosen.point {
        Some(point) => Destination::Point(point.clone()),
        None => Destination::Address {
            postal: chosen.zip.clone().unwrap_or_default(),
            address: order.address.clone(),
        },
    };
    let mut items = Vec::new();
    let mut grams: u32 = 0;
    // The parcel is as large as its largest product, in centimetres.
    let (mut length, mut width, mut height) = (1, 1, 1);
    let cm = |mm: Option<i64>| to_u32((mm.unwrap_or(0) + 9) / 10).clamp(1, 1000);
    for l in delivery::parcel_lines(page.db, id).await? {
        let amount = to_u32((l.quantity_e4 + Fixed::ONE.0 - 1) / Fixed::ONE.0).max(1);
        let weight = to_u32(l.weight.unwrap_or(i64::from(config.default_weight))).max(1);
        grams = grams.saturating_add(weight.saturating_mul(amount));
        length = length.max(cm(l.length));
        width = width.max(cm(l.width));
        height = height.max(cm(l.height));
        items.push(ShipmentItem {
            name: l.name,
            ware_key: l.code,
            amount,
            weight,
            cost: l.price,
        });
    }
    let shipment = Shipment {
        number: id.to_string(),
        tariff,
        from,
        to,
        recipient_name: order.name.clone(),
        recipient_phone: order.phone.clone(),
        package: Package {
            weight: grams.max(1),
            length,
            width,
            height,
        },
        items,
    };
    match cdek.create_order(&shipment).await {
        Ok(uuid) => {
            delivery::set_registered(page.db, id, &uuid).await?;
            page.log(
                MODULE,
                "order.ship",
                "order",
                id,
                format!("order {id}: sent to СДЭК"),
            )
            .await?;
            Ok(None)
        }
        Err(error) => Ok(Some(format!("СДЭК: {error}"))),
    }
}
