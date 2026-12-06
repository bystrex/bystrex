//! СДЭК, API v2: the delivery price and term for a parcel, and pickup points of
//! a city. The client authenticates with OAuth client credentials; the token
//! is kept until shortly before it expires. Prices come as decimal numbers and
//! are read as text into minor units, never through floating point.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bystrex_core::money;
use serde::Serialize;
use serde_json::{json, Value};

mod shipment;

pub use shipment::{Destination, Origin, Shipment, ShipmentItem, Tracking};

pub const API: &str = "https://api.cdek.ru/v2";
/// The test environment with public test credentials.
pub const TEST_API: &str = "https://api.edu.cdek.ru/v2";
const TIMEOUT: Duration = Duration::from_secs(15);
/// Pickup points read for one city at most.
const MAX_POINTS: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum CdekError {
    #[error("СДЭК is not reachable: {0}")]
    Http(#[from] reqwest::Error),
    #[error("СДЭК refused ({status}): {message}")]
    Refused { status: u16, message: String },
    #[error("СДЭК answered something unexpected: {0}")]
    Malformed(&'static str),
    #[error("{0}")]
    Invalid(String),
}

/// A parcel: weight in grams, sides in centimetres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Package {
    pub weight: u32,
    pub length: u32,
    pub width: u32,
    pub height: u32,
}

/// Where from or to: a СДЭК city code or a postal code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    City(u32),
    Postal(String),
}

impl Location {
    fn json(&self) -> Value {
        match self {
            Self::City(code) => json!({"code": code}),
            Self::Postal(code) => json!({"postal_code": code}),
        }
    }
}

/// The price and term of a tariff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Quote {
    pub tariff: u32,
    /// Total in minor units of `currency`.
    pub price: i64,
    pub currency: String,
    pub days_min: u32,
    pub days_max: u32,
}

/// A pickup point (ПВЗ or postamat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Point {
    pub code: String,
    pub name: String,
    pub address: String,
    pub work_time: String,
    pub kind: String,
}

#[derive(Debug)]
pub struct Cdek {
    account: String,
    secret: String,
    api: String,
    client: reqwest::Client,
    token: Mutex<Option<(String, Instant)>>,
}

/// A decimal JSON number or string as minor units, without floating point.
pub fn minor(value: &Value, iso: &str) -> Option<i64> {
    let text = match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    money::parse_minor(&text, iso)
}

fn refused(status: reqwest::StatusCode, body: &Value) -> CdekError {
    let message = body["errors"][0]["message"]
        .as_str()
        .or_else(|| body["error_description"].as_str())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect();
    CdekError::Refused {
        status: status.as_u16(),
        message,
    }
}

/// A СДЭК code: digits, letters and `-` only, so it is safe in a query.
fn valid_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 32
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

impl Cdek {
    pub fn new(account: &str, secret: &str) -> Result<Self, CdekError> {
        Self::with_api(account, secret, API)
    }

    /// A client of another API address: the test environment or a test server.
    pub fn with_api(account: &str, secret: &str, api: &str) -> Result<Self, CdekError> {
        if account.is_empty() || secret.is_empty() {
            return Err(CdekError::Invalid(
                "СДЭК needs an account and a secret".into(),
            ));
        }
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            account: account.to_owned(),
            secret: secret.to_owned(),
            api: api.trim_end_matches('/').to_owned(),
            client,
            token: Mutex::new(None),
        })
    }

    fn cached(&self) -> Option<String> {
        let guard = self.token.lock().ok()?;
        guard
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(t, _)| t.clone())
    }

    async fn token(&self) -> Result<String, CdekError> {
        if let Some(token) = self.cached() {
            return Ok(token);
        }
        let response = self
            .client
            .post(format!("{}/oauth/token", self.api))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.account.as_str()),
                ("client_secret", self.secret.as_str()),
            ])
            .send()
            .await?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(refused(status, &body));
        }
        let token = body["access_token"]
            .as_str()
            .filter(|t| !t.is_empty() && t.len() < 8192)
            .ok_or(CdekError::Malformed("no access_token"))?
            .to_owned();
        let life = body["expires_in"].as_u64().unwrap_or(0).saturating_sub(60);
        if let Ok(mut guard) = self.token.lock() {
            *guard = Some((token.clone(), Instant::now() + Duration::from_secs(life)));
        }
        Ok(token)
    }

    async fn call(&self, request: reqwest::RequestBuilder) -> Result<Value, CdekError> {
        let token = self.token().await?;
        let response = request.bearer_auth(token).send().await?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if status == reqwest::StatusCode::UNAUTHORIZED {
            if let Ok(mut guard) = self.token.lock() {
                *guard = None;
            }
        }
        if !status.is_success() {
            return Err(refused(status, &body));
        }
        Ok(body)
    }

    /// The price and term of `tariff` for the parcels.
    pub async fn quote(
        &self,
        tariff: u32,
        from: &Location,
        to: &Location,
        packages: &[Package],
    ) -> Result<Quote, CdekError> {
        if packages.is_empty() || packages.iter().any(|p| p.weight == 0) {
            return Err(CdekError::Invalid("a parcel needs a weight".into()));
        }
        let body = json!({
            "tariff_code": tariff,
            "from_location": from.json(),
            "to_location": to.json(),
            "packages": packages,
        });
        let answer = self
            .call(
                self.client
                    .post(format!("{}/calculator/tariff", self.api))
                    .json(&body),
            )
            .await?;
        if let Some(error) = answer["errors"].as_array().and_then(|e| e.first()) {
            let message = error["message"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect();
            return Err(CdekError::Refused {
                status: 200,
                message,
            });
        }
        let currency = answer["currency"].as_str().unwrap_or("RUB");
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(CdekError::Malformed("currency"));
        }
        let price = minor(&answer["total_sum"], currency)
            .or_else(|| minor(&answer["delivery_sum"], currency))
            .filter(|p| *p >= 0)
            .ok_or(CdekError::Malformed("no price"))?;
        let days = |key: &str| answer[key].as_u64().and_then(|d| u32::try_from(d).ok());
        let days_min = days("period_min").ok_or(CdekError::Malformed("no term"))?;
        Ok(Quote {
            tariff,
            price,
            currency: currency.to_owned(),
            days_min,
            days_max: days("period_max").unwrap_or(days_min).max(days_min),
        })
    }

    /// Pickup points of a СДЭК city or a postal code.
    pub async fn points(&self, at: &Location) -> Result<Vec<Point>, CdekError> {
        let query = match at {
            Location::City(code) => ("city_code", code.to_string()),
            Location::Postal(code) => ("postal_code", code.clone()),
        };
        let answer = self
            .call(
                self.client
                    .get(format!("{}/deliverypoints", self.api))
                    .query(&[query]),
            )
            .await?;
        let list = answer
            .as_array()
            .ok_or(CdekError::Malformed("not a list"))?;
        let text = |v: &Value, max: usize| -> String {
            v.as_str()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(max)
                .collect()
        };
        Ok(list
            .iter()
            .take(MAX_POINTS)
            .filter_map(|p| {
                let code = p["code"].as_str().filter(|c| valid_code(c))?;
                Some(Point {
                    code: code.to_owned(),
                    name: text(&p["name"], 200),
                    address: text(&p["location"]["address"], 300),
                    work_time: text(&p["work_time"], 200),
                    kind: text(&p["type"], 16),
                })
            })
            .collect())
    }
}
