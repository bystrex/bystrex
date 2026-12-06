//! Price rounding rules of a price type: rows "price from — method —
//! precision". The row with the largest threshold strictly below the price
//! applies; the price is divided by the precision, the quotient rounded and
//! multiplied back. All in minor units, so there is no float error to allow for.

use super::Fixed;

/// How the quotient is rounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Half up.
    Math,
    Up,
    Down,
}

impl Method {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "math" => Some(Self::Math),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Math => "math",
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

/// Precisions allowed, as in 1C-Bitrix, in ten-thousandths.
pub const PRECISIONS: &[i64] = &[
    1, 10, 50, 100, 200, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000,
    500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000, 50_000_000,
];

/// One rule row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoundingRule {
    /// The threshold in minor units: the row applies to prices above it.
    pub price_from: i64,
    pub method: Method,
    pub precision: Fixed,
}

/// The precision in minor units of a currency with `digits`; `None` if it is
/// finer than one minor unit (such a rule changes nothing in this currency).
fn step(precision: Fixed, digits: u32) -> Option<i64> {
    let scaled = i128::from(precision.0) * 10_i128.pow(digits);
    (scaled % 10_000 == 0 && scaled > 0)
        .then(|| i64::try_from(scaled / 10_000).ok())
        .flatten()
}

/// Rounds a price in minor units by the rules of its price type.
pub fn round(price: i64, digits: u32, rules: &[RoundingRule]) -> i64 {
    if price <= 0 {
        return price;
    }
    let Some(rule) = rules
        .iter()
        .filter(|r| r.price_from < price)
        .max_by_key(|r| r.price_from)
    else {
        return price;
    };
    let Some(step) = step(rule.precision, digits) else {
        return price;
    };
    let (q, r) = (price / step, price % step);
    let q = match rule.method {
        Method::Down => q,
        Method::Up => q + i64::from(r > 0),
        Method::Math => q + i64::from(r * 2 >= step),
    };
    q.saturating_mul(step)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(from: i64, method: Method, precision: &str) -> RoundingRule {
        RoundingRule {
            price_from: from,
            method,
            precision: Fixed::parse(precision).unwrap(),
        }
    }

    #[test]
    fn single_rules() {
        let r = |m, p| [rule(0, m, p)];
        assert_eq!(round(123_456, 2, &r(Method::Up, "10")), 124_000);
        assert_eq!(round(123_456, 2, &r(Method::Math, "10")), 123_000);
        assert_eq!(round(123_500, 2, &r(Method::Math, "10")), 124_000);
        assert_eq!(round(9_999, 2, &r(Method::Down, "1")), 9_900);
        assert_eq!(round(1_234, 2, &r(Method::Up, "0.5")), 1_250);
        assert_eq!(round(1_200, 2, &r(Method::Up, "0.5")), 1_200);
        // Finer than a kopeck: nothing to round.
        assert_eq!(round(1_234, 2, &r(Method::Up, "0.005")), 1_234);
        // A basket price after a discount: 999 − 7% = 929.07, up to 10 → 930.
        assert_eq!(round(92_907, 2, &r(Method::Up, "10")), 93_000);
    }

    #[test]
    fn thresholds_are_strict() {
        let rules = [
            rule(0, Method::Math, "1"),
            rule(100_000, Method::Up, "10"),
            rule(1_000_000, Method::Up, "100"),
        ];
        assert_eq!(round(99_960, 2, &rules), 100_000);
        assert_eq!(round(100_000, 2, &rules), 100_000);
        assert_eq!(round(100_040, 2, &rules), 101_000);
        assert_eq!(round(1_234_500, 2, &rules), 1_240_000);
        assert_eq!(round(0, 2, &rules), 0);
        assert_eq!(round(500, 2, &[]), 500);
    }
}
