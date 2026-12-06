//! 1C exchange: streaming parsing of CommerceML 2.x and 3.1 and the
//! `/bitrix/admin/1c_exchange.php` protocol state machine.
//!
//! Exchange files are never loaded into memory whole: parsing follows XML events
//! and yields finished records: a group, a property, a product, an offer.

pub mod cml;
pub mod convert;
pub mod exchange;
pub mod orders;

// This dependency selects the decompression backend for `zip`.
use flate2 as _;

pub use bystrex_core::money::{currency, Fixed};
pub use cml::{Item, Limits, Parser};
pub use convert::{Converter, Records, State};

/// Exchange file parsing error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("exchange file read error: {0}")]
    Io(#[from] std::io::Error),
    #[error("XML error near byte {pos}: {message}")]
    Xml { pos: u64, message: String },
    #[error("{0}")]
    Value(String),
    #[error("limit exceeded: {0}")]
    Limit(String),
    /// The exchange cannot continue; the text goes to 1C as is.
    #[error("{0}")]
    Fatal(String),
}
