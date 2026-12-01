//! Exchange rates and conversion without `f64`.
//!
//! A rate means "`nominal` units of the currency cost `rate` of the base": USD 90.50 per 1,
//! CNY 125.00 per 10. The coefficient from A to B = (rate_A / nominal_A) /
//! (rate_B / nominal_B) is computed as a fraction in `i128`; the amount is rounded once,
//! at the end, half away from zero.

use super::Fixed;

/// Rate of a currency to the base: `nominal` units cost `rate` of the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub nominal: i64,
    pub rate: Fixed,
}

impl Rate {
    /// Rate of the base currency to itself.
    pub const BASE: Rate = Rate {
        nominal: 1,
        rate: Fixed::ONE,
    };

    pub fn new(nominal: i64, rate: Fixed) -> Self {
        Self { nominal, rate }
    }
}

/// Conversion coefficient as a fraction `(numerator, denominator)`. A zero or
/// negative rate or nominal on either side gives `None`: "no rate".
pub fn factor(from: Rate, to: Rate) -> Option<(i128, i128)> {
    if from.nominal <= 0 || to.nominal <= 0 || from.rate.0 <= 0 || to.rate.0 <= 0 {
        return None;
    }
    let num = i128::from(from.rate.0) * i128::from(to.nominal);
    let den = i128::from(from.nominal) * i128::from(to.rate.0);
    Some((num, den))
}

fn pow10(n: u32) -> i128 {
    10i128.pow(n)
}

/// Division rounding half away from zero.
fn div_round(num: i128, den: i128) -> i128 {
    let q = num / den;
    let r = num % den;
    if r.abs() * 2 >= den.abs() {
        q + num.signum() * den.signum()
    } else {
        q
    }
}

/// Amount `amount` in minor units of a currency with `from_digits` places
/// to minor units of a currency with `to_digits` places. `None` means no rate
/// or the result does not fit into `i64`.
pub fn convert_minor(
    amount: i64,
    from_digits: u32,
    from: Rate,
    to_digits: u32,
    to: Rate,
) -> Option<i64> {
    let (num, den) = factor(from, to)?;
    let num = i128::from(amount)
        .checked_mul(num)?
        .checked_mul(pow10(to_digits))?;
    let den = den.checked_mul(pow10(from_digits))?;
    i64::try_from(div_round(num, den)).ok()
}

/// Rate `x`, set against the previous base, to the new base with rate `base`
/// (also against the previous one). The nominal grows by powers of 10 while the rate is below 1, so
/// four decimal places do not eat the precision: 1 RUB to USD 90.50 is
/// 1.1050 per 100. `None` means one of the sides has no rate.
pub fn rebase(x: Rate, base: Rate) -> Option<Rate> {
    factor(x, base)?;
    const MAX_NOMINAL: i64 = 1_000_000;
    let mut nominal = x.nominal;
    loop {
        // nominal units of x = nominal · (rate_x / nominal_x) of the previous base
        // = nominal · rate_x · nominal_b / (nominal_x · rate_b) of the new one.
        let num = i128::from(nominal)
            .checked_mul(i128::from(x.rate.0))?
            .checked_mul(i128::from(base.nominal))?
            .checked_mul(i128::from(Fixed::ONE.0))?;
        let den = i128::from(x.nominal).checked_mul(i128::from(base.rate.0))?;
        let rate = i64::try_from(div_round(num, den)).ok()?;
        if rate >= Fixed::ONE.0 || nominal >= MAX_NOMINAL {
            return (rate > 0).then(|| Rate::new(nominal, Fixed(rate)));
        }
        nominal *= 10;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(nominal: i64, rate: &str) -> Rate {
        Rate::new(nominal, Fixed::parse(rate).unwrap_or_default())
    }

    #[test]
    fn converts_through_base_rates() {
        let (usd, cny) = (rate(1, "90.50"), rate(10, "125.00"));
        // 1 USD = 7.24 CNY; 100 USD → 724 CNY.
        assert_eq!(convert_minor(10_000, 2, usd, 2, cny), Some(72_400));
        assert_eq!(convert_minor(100, 2, usd, 2, cny), Some(724));
        // Rubles to dollars: 1000 ₽ / 90.5 = 11.049… → 11.05.
        assert_eq!(convert_minor(100_000, 2, Rate::BASE, 2, usd), Some(1_105));
        // A currency without a fractional part.
        assert_eq!(
            convert_minor(100_000, 2, Rate::BASE, 0, rate(1, "0.62")),
            Some(1_613)
        );
        assert_eq!(convert_minor(-100_000, 2, Rate::BASE, 2, usd), Some(-1_105));
    }

    #[test]
    fn rebases_to_new_base_currency() {
        let usd = rate(1, "90.50");
        // The previous base (ruble, 1/1) to the dollar: 1.1050 per 100.
        assert_eq!(rebase(Rate::BASE, usd), Some(rate(100, "1.105")));
        // CNY 125 ₽ per 10 → 1.3812 $ per 10.
        assert_eq!(rebase(rate(10, "125"), usd), Some(rate(10, "1.3812")));
        // The new base itself is 1 per 1.
        assert_eq!(rebase(usd, usd), Some(Rate::BASE));
        assert_eq!(rebase(rate(1, "0"), usd), None);
        assert_eq!(rebase(usd, rate(1, "0")), None);
        // A very cheap currency hits the nominal limit, not zero.
        let tiny = rebase(rate(1, "0.0001"), rate(1, "100000")).unwrap();
        assert_eq!(tiny.nominal, 1_000_000);
    }

    #[test]
    fn missing_rate_is_none() {
        assert_eq!(convert_minor(100, 2, rate(0, "90.5"), 2, Rate::BASE), None);
        assert_eq!(convert_minor(100, 2, rate(1, "0"), 2, Rate::BASE), None);
        assert_eq!(convert_minor(100, 2, Rate::BASE, 2, rate(1, "-1")), None);
        assert_eq!(
            convert_minor(i64::MAX, 2, rate(1, "100000"), 2, rate(1, "0.0001")),
            None
        );
    }
}
