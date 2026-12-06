//! Online payment of a placed order: the "Pay" button of the order page sends
//! `PAY_ORDER=<id>`; the shop creates a payment at the provider and sends the
//! buyer to the provider's page. The provider's notification at
//! [`NOTIFY_PATH`] is checked by asking the provider again; the order becomes
//! paid only when the provider confirms the full amount.

use axum::http::StatusCode;
use axum::response::Response;
use bystrex_commerce::yookassa::{self, YooKassa};
use bystrex_commerce::{
    payment, Customer, NewPayment, Payment, PaymentProvider, Receipt, ReceiptItem,
};
use bystrex_core::payment::PaymentConfig;
use bystrex_db::sale::payment::{self as rows, Settled};
use bystrex_db::sale::{basket, order, Order};
use bystrex_db::Db;

use super::Visitor;
use crate::error_page;
use crate::state::AppState;

/// Where ЮKassa sends notifications, as the Bitrix payment handler address.
pub const NOTIFY_PATH: &str = "/bitrix/tools/sale_ps_result.php";
const PROVIDER: &str = "yookassa";

pub(crate) fn is_pay(pairs: &[(String, String)]) -> bool {
    pairs.iter().any(|(k, _)| k == "PAY_ORDER")
}

/// The provider of the site, if payment is on and its key is set.
pub(crate) fn provider(config: &PaymentConfig) -> Option<YooKassa> {
    if config.provider != PROVIDER {
        return None;
    }
    let secret = config.secret()?;
    let api = config.api.as_deref().unwrap_or(yookassa::API);
    match YooKassa::with_api(&config.shop_id, &secret, api) {
        Ok(k) => Some(k),
        Err(error) => {
            tracing::warn!(%error, "payment provider");
            None
        }
    }
}

fn receipt(config: &PaymentConfig, o: &Order) -> Option<Receipt> {
    config.receipts.then(|| Receipt {
        customer: Customer {
            email: Some(o.email.clone()).filter(|e| !e.is_empty()),
            phone: Some(o.phone.clone()).filter(|p| !p.is_empty()),
        },
        items: o
            .lines
            .iter()
            .map(|l| ReceiptItem {
                description: l.name.clone(),
                quantity: l.quantity,
                price: l.price,
                vat_code: config.vat_code,
                subject: config.payment_subject.clone(),
                mode: config.payment_mode.clone(),
                mark_code: None,
            })
            .chain(
                o.delivery
                    .iter()
                    .filter(|d| d.price > 0)
                    .map(|d| ReceiptItem {
                        // The receipt rows must add up to the payment: delivery is a row.
                        description: "Delivery".to_owned(),
                        quantity: bystrex_core::money::Fixed::ONE,
                        price: d.price,
                        vat_code: config.vat_code,
                        subject: "service".to_owned(),
                        mode: config.payment_mode.clone(),
                        mark_code: None,
                    }),
            )
            .collect(),
    })
}

fn redirect(to: &str) -> Response {
    let mut response = error_page::plain(StatusCode::SEE_OTHER);
    if let Ok(value) = to.parse() {
        response
            .headers_mut()
            .insert(axum::http::header::LOCATION, value);
    }
    response
}

/// Starts paying the visitor's order; the answer is the provider's page, or
/// the order page with `PAY_STATUS=error`.
pub(crate) async fn start(
    state: &AppState,
    visitor: &Visitor,
    back: &str,
    pairs: &[(String, String)],
) -> Result<Response, bystrex_db::DbError> {
    let db = state.db();
    let id = pairs
        .iter()
        .find(|(k, _)| k == "PAY_ORDER")
        .and_then(|(_, v)| v.trim().parse::<i64>().ok());
    let order = match (id, basket::find_guest(db, &visitor.token_hash()).await?) {
        (Some(id), Some(fuser)) => order::of_owner(db, fuser, id).await?,
        _ => None,
    };
    let Some(o) = order else {
        return Ok(error_page::plain(StatusCode::NOT_FOUND));
    };
    let failed = format!("{back}?ORDER_ID={}&PAY_STATUS=error", o.id);
    let (config, base) = {
        let site = state.site().await;
        let c = &site.project.config;
        (
            c.payment.clone(),
            c.site().base_url.trim_end_matches('/').to_owned(),
        )
    };
    let Some(kassa) = provider(&config) else {
        return Ok(redirect(&failed));
    };
    if let Some(p) = rows::pending(db, o.id).await? {
        if let Some(url) = p.confirmation_url.filter(|u| u.starts_with("https://")) {
            return Ok(redirect(&url));
        }
    }
    let Some(key) = payment::new_key() else {
        return Ok(redirect(&failed));
    };
    let Some(row) = rows::start(db, o.id, PROVIDER, &key).await? else {
        return Ok(redirect(&format!("{back}?ORDER_ID={}", o.id)));
    };
    let request = NewPayment {
        order_id: o.id,
        amount: row.amount,
        currency: row.currency.clone(),
        description: format!("Order No. {}", o.id),
        return_url: format!("{base}{back}?ORDER_ID={}", o.id),
        idempotence_key: key,
        receipt: receipt(&config, &o),
    };
    match kassa.create(&request).await {
        Ok(p) => {
            let url = p.confirmation_url.clone();
            rows::attach(db, row.id, &p.id, p.status.as_str(), url.as_deref()).await?;
            Ok(redirect(url.as_deref().unwrap_or(&failed)))
        }
        Err(error) => {
            tracing::warn!(%error, order = o.id, "payment not created");
            rows::fail(db, row.id).await?;
            Ok(redirect(&failed))
        }
    }
}

/// Saves what the provider says about its payment.
async fn save(db: &Db, p: &Payment) -> Result<Settled, bystrex_db::DbError> {
    let settled = rows::settle(
        db,
        PROVIDER,
        &p.id,
        p.status.as_str(),
        p.paid,
        p.amount,
        &p.currency,
    )
    .await?;
    match settled {
        Settled::Mismatch => {
            tracing::warn!(payment = %p.id, "payment amount differs from the order")
        }
        Settled::Saved(true) => tracing::info!(payment = %p.id, "order paid"),
        _ => {}
    }
    Ok(settled)
}

/// A provider notification: only the payment id is taken from it.
async fn notify(state: &AppState, body: &[u8]) -> Response {
    let config = state.site().await.project.config.payment.clone();
    let Some(kassa) = provider(&config) else {
        return error_page::plain(StatusCode::NOT_FOUND);
    };
    let id = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["object"]["id"].as_str().map(str::to_owned))
        .filter(|id| payment::valid_id(id));
    let Some(id) = id else {
        return error_page::plain(StatusCode::BAD_REQUEST);
    };
    match kassa.fetch(&id).await {
        Ok(p) => match save(state.db(), &p).await {
            Ok(_) => error_page::plain(StatusCode::OK),
            Err(error) => {
                tracing::error!(%error, "payment notification");
                error_page::plain(StatusCode::INTERNAL_SERVER_ERROR)
            }
        },
        // The provider does not know it: a forged notification.
        Err(bystrex_commerce::PaymentError::Refused { status: 404, .. }) => {
            error_page::plain(StatusCode::OK)
        }
        // The provider is unreachable: it will repeat the notification.
        Err(error) => {
            tracing::warn!(%error, "payment check");
            error_page::plain(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

/// On the order page: asks the provider about the order's waiting payment, so
/// a buyer who came back sees it paid without waiting for the notification.
pub(crate) async fn sync(
    db: &Db,
    config: &PaymentConfig,
    order: i64,
) -> Result<(), bystrex_db::DbError> {
    let Some(kassa) = provider(config) else {
        return Ok(());
    };
    let Some(external) = rows::pending(db, order).await?.and_then(|p| p.external_id) else {
        return Ok(());
    };
    match kassa.fetch(&external).await {
        Ok(p) => {
            save(db, &p).await?;
        }
        Err(error) => tracing::info!(%error, "payment check on return"),
    }
    Ok(())
}

/// The handler of [`NOTIFY_PATH`].
pub(crate) async fn notify_route(
    axum::extract::State(state): axum::extract::State<AppState>,
    body: axum::body::Bytes,
) -> Response {
    notify(&state, &body).await
}
