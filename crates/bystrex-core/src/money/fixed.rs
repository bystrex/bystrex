//! CommerceML decimal numbers without `f64`: prices, quantities, coefficients.

use std::fmt;

/// A number with four decimal places: `12.5` is stored as `125000`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub struct Fixed(pub i64);

const SCALE: u32 = 4;
const ONE: i64 = 10_000;

impl Fixed {
    pub const ONE: Fixed = Fixed(ONE);

    /// Parses `1234.50`, `1 234,5`, `-3`. Extra fraction digits are rounded
    /// half up. An exponent, an empty string and overflow give `None`.
    pub fn parse(raw: &str) -> Option<Fixed> {
        let s: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}'))
            .collect();
        let (neg, s) = match s.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, s.strip_prefix('+').unwrap_or(&s)),
        };
        let (int, frac) = match s.find(['.', ',']) {
            Some(i) => (&s[..i], &s[i + 1..]),
            None => (s, ""),
        };
        if (int.is_empty() && frac.is_empty())
            || !int.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let mut value: i64 = 0;
        for b in int.bytes() {
            value = value.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        }
        value = value.checked_mul(ONE)?;
        let mut unit = ONE / 10;
        let mut bytes = frac.bytes();
        for b in bytes.by_ref() {
            value = value.checked_add(i64::from(b - b'0') * unit)?;
            unit /= 10;
            if unit == 0 {
                break;
            }
        }
        if bytes.next().is_some_and(|b| b >= b'5') {
            value = value.checked_add(1)?;
        }
        Some(Fixed(if neg { -value } else { value }))
    }

    /// Amount in minor units of a currency with `digits` places (the ruble has 2),
    /// rounded half away from zero.
    pub fn to_minor(self, digits: u32) -> Option<i64> {
        if digits >= SCALE {
            return self.0.checked_mul(10_i64.checked_pow(digits - SCALE)?);
        }
        let div = 10_i64.pow(SCALE - digits);
        let half = div / 2;
        let q = self.0 / div;
        let r = self.0 % div;
        Some(if r >= half {
            q + 1
        } else if r <= -half {
            q - 1
        } else {
            q
        })
    }
}

impl fmt::Display for Fixed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        let int = abs / ONE as u64;
        let frac = abs % ONE as u64;
        if frac == 0 {
            return write!(f, "{sign}{int}");
        }
        let digits = format!("{frac:04}");
        write!(f, "{sign}{int}.{}", digits.trim_end_matches('0'))
    }
}

/// In JSON, a decimal string: `"12.5"`, with no loss of precision.
impl serde::Serialize for Fixed {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::Fixed;

    #[test]
    fn parses_commerceml_numbers() {
        assert_eq!(Fixed::parse("1234.50"), Some(Fixed(12_345_000)));
        assert_eq!(Fixed::parse("1 234,5"), Some(Fixed(12_345_000)));
        assert_eq!(Fixed::parse("-3"), Some(Fixed(-30_000)));
        assert_eq!(Fixed::parse(".5"), Some(Fixed(5_000)));
        assert_eq!(Fixed::parse("0.12345"), Some(Fixed(1_235)));
        assert_eq!(Fixed::parse("0.12344"), Some(Fixed(1_234)));
        for bad in [
            "",
            " ",
            "1e5",
            "abc",
            "1.2.3",
            "--1",
            "92233720368547758070",
        ] {
            assert_eq!(Fixed::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn converts_to_minor_units() {
        let f = |s| Fixed::parse(s).and_then(|v| v.to_minor(2));
        assert_eq!(f("1234.50"), Some(123_450));
        assert_eq!(f("0.005"), Some(1));
        assert_eq!(f("0.0049"), Some(0));
        assert_eq!(f("-0.005"), Some(-1));
        assert_eq!(Fixed::parse("12.5").and_then(|v| v.to_minor(0)), Some(13));
        assert_eq!(
            Fixed::parse("1.2345").and_then(|v| v.to_minor(6)),
            Some(1_234_500)
        );
        assert_eq!(Fixed(12_500).to_string(), "1.25");
        assert_eq!(Fixed(-30_000).to_string(), "-3");
    }
}
