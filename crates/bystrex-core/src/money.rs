//! Money without `f64`: fixed-point decimal numbers and currency codes.
//! Amounts are stored in minor units (`i64`) together with the currency code.

pub mod currency;
pub mod discount;
mod fixed;
pub mod format;
pub mod rate;
pub mod rounding;

pub use fixed::Fixed;
pub use rate::Rate;

/// Amount `raw` ("4990.50", "2 490,00") in minor units of currency `iso`.
pub fn parse_minor(raw: &str, iso: &str) -> Option<i64> {
    Fixed::parse(raw)?.to_minor(currency::minor_digits(iso))
}
