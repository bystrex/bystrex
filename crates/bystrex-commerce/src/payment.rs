//! A payment provider as the shop sees it: create a payment for an order and
//! ask its state. Notifications from a provider are never trusted as they are:
//! the shop asks the provider again with [`PaymentProvider::fetch`].

use std::future::Future;

use crate::receipt::Receipt;

#[derive(Debug, thiserror::Error)]
pub enum PaymentError {
    #[error("payment provider request: {0}")]
    Http(#[from] reqwest::Error),
    #[error("payment provider answered {status}: {message}")]
    Refused { status: u16, message: String },
    #[error("payment provider answer is malformed: {0}")]
    Malformed(String),
    #[error("{0}")]
    Invalid(String),
}

/// What the shop asks to pay.
#[derive(Debug, Clone)]
pub struct NewPayment {
    pub order_id: i64,
    /// Minor units of [`Self::currency`].
    pub amount: i64,
    pub currency: String,
    pub description: String,
    /// Where the buyer comes back after paying: an absolute address of the site.
    pub return_url: String,
    /// Same key, same payment: a retried request does not charge twice.
    pub idempotence_key: String,
    pub receipt: Option<Receipt>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentStatus {
    Pending,
    WaitingForCapture,
    Succeeded,
    Canceled,
}

impl PaymentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::WaitingForCapture => "waiting_for_capture",
            Self::Succeeded => "succeeded",
            Self::Canceled => "canceled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "pending" => Self::Pending,
            "waiting_for_capture" => Self::WaitingForCapture,
            "succeeded" => Self::Succeeded,
            "canceled" => Self::Canceled,
            _ => return None,
        })
    }
}

/// A payment as the provider keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    pub id: String,
    pub status: PaymentStatus,
    pub paid: bool,
    pub amount: i64,
    pub currency: String,
    /// The provider page the buyer pays on; `https` only.
    pub confirmation_url: Option<String>,
    /// The order id the payment was created for, from its metadata.
    pub order_id: Option<i64>,
    pub test: bool,
}

pub trait PaymentProvider {
    fn create(&self, p: &NewPayment) -> impl Future<Output = Result<Payment, PaymentError>> + Send;
    fn fetch(&self, id: &str) -> impl Future<Output = Result<Payment, PaymentError>> + Send;
}

/// A provider payment id that is safe to put in a URL path.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A random idempotence key.
pub fn new_key() -> Option<String> {
    let mut buf = [0u8; 16];
    getrandom::fill(&mut buf).ok()?;
    Some(buf.iter().map(|b| format!("{b:02x}")).collect())
}
