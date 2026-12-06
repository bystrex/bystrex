//! The "Shop" module on the storefront: the visitor's basket cookie, the form
//! token, the basket in page variables and the basket actions.
//!
//! A visitor gets a random token in the [`COOKIE`] cookie with the first page.
//! The database keeps only its hash. Basket forms carry `sessid`, derived from
//! the token: a page of another site cannot know it, so it cannot change the basket.

mod actions;
mod checkout;
pub(crate) mod delivery;
mod page;
mod pay;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use sha2::{Digest, Sha256};

use crate::state::AppState;

pub(crate) use actions::{handle, posted};
pub(crate) use page::page_vars;
pub(crate) use pay::{notify_route, NOTIFY_PATH};

/// Data of the basket blocks: the page's `basket` and `bitrix_sessid`; without
/// them (trial render, the shop is off) an empty basket.
pub(crate) fn block_data(state: &minijinja::State) -> serde_json::Value {
    let basket = state
        .lookup(CTX_BASKET)
        .and_then(|v| serde_json::to_value(&v).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(page::empty);
    let sessid = state
        .lookup(CTX_SESSID)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    let lookup = |key: &str| {
        state
            .lookup(key)
            .and_then(|v| serde_json::to_value(&v).ok())
            .unwrap_or(serde_json::Value::Null)
    };
    serde_json::json!({
        "basket": basket,
        "sessid": sessid,
        "basket_url": actions::BASKET_URL,
        "order_url": actions::ORDER_URL,
        "order": lookup(checkout::CTX_ORDER),
        "form": lookup(checkout::CTX_FORM),
        "coupon_status": lookup("coupon_status"),
        "delivery": lookup(CTX_DELIVERY),
        "has_delivery": state.lookup(CTX_HAS_DELIVERY).is_some_and(|v| v.is_true()),
    })
}

/// Page variable with delivery offers for the entered postal code.
pub const CTX_DELIVERY: &str = "delivery_options";
/// Page variable: the shop has delivery services, the checkout asks for a postal code.
pub const CTX_HAS_DELIVERY: &str = "has_delivery";
/// The basket cookie.
pub const COOKIE: &str = "BYSTREX_SALE_UID";
/// The form token field, as in Bitrix.
pub const SESSID: &str = "sessid";
/// Page variable with the visitor's basket.
pub const CTX_BASKET: &str = "basket";
/// Page variable with the form token (`bitrix_sessid()` in Bitrix).
pub const CTX_SESSID: &str = "bitrix_sessid";
/// The cookie lives as long as a guest basket is kept.
const COOKIE_DAYS: i64 = bystrex_db::sale::basket::GUEST_DAYS;

/// The visitor of this request: their basket token.
#[derive(Debug, Clone)]
pub struct Visitor {
    pub token: String,
}

impl Visitor {
    pub fn token_hash(&self) -> String {
        hex(&Sha256::digest(self.token.as_bytes()))
    }

    /// The form token: a hash of the basket token with its own prefix, so the
    /// page does not reveal the cookie value.
    pub fn sessid(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"bystrex-sessid:");
        h.update(self.token.as_bytes());
        hex(&h.finalize())[..32].to_owned()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The token from the cookie, if it has the expected form (64 hex digits).
fn from_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value.to_owned())
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn new_token() -> Option<String> {
    let mut buf = [0u8; 32];
    getrandom::fill(&mut buf).ok()?;
    Some(hex(&buf))
}

/// Gives every visitor of a site with the shop a basket token: the request gets
/// [`Visitor`], an HTML response to a visitor without the cookie sets it.
pub async fn layer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let site = state.site().await;
    if !site.project.config.modules.shop {
        return next.run(request).await;
    }
    let secure = site.project.config.site().base_url.starts_with("https://");
    drop(site);
    let (token, fresh) = match from_cookie(request.headers()) {
        Some(token) => (token, false),
        None => match new_token() {
            Some(token) => (token, true),
            None => return next.run(request).await,
        },
    };
    request.extensions_mut().insert(Visitor {
        token: token.clone(),
    });
    let mut response = next.run(request).await;
    let html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    if fresh && html {
        let cookie = format!(
            "{COOKIE}={token}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{}",
            COOKIE_DAYS * 86_400,
            if secure { "; Secure" } else { "" }
        );
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    response
}
