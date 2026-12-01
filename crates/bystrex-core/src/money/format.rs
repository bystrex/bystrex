//! Price output by the currency format: the `# руб.` template, separators, decimals,
//! hiding insignificant zeros.

/// Currency format for the site language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Format {
    /// Template: each `#` not preceded by `&` is replaced with the number.
    pub template: String,
    pub dec_point: String,
    pub thousands_sep: String,
    /// Decimal places in output.
    pub decimals: u32,
    /// Hide the fraction if it is zero when rounded to `decimals`.
    pub hide_zero: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            template: "#".to_owned(),
            dec_point: ".".to_owned(),
            thousands_sep: " ".to_owned(),
            decimals: 2,
            hide_zero: false,
        }
    }
}

/// Rounding half away from zero to `to` places of a number with `from` places.
fn rescale(minor: i64, from: u32, to: u32) -> i128 {
    let v = i128::from(minor);
    if to >= from {
        return v * 10i128.pow(to - from);
    }
    let d = 10i128.pow(from - to);
    let (q, r) = (v / d, v % d);
    if r.abs() * 2 >= d {
        q + v.signum()
    } else {
        q
    }
}

fn group(int: &str, sep: &str) -> String {
    let mut out = String::with_capacity(int.len() + int.len() / 3 * sep.len());
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

/// A number without a template: `minor` is the amount in minor units with `digits` places.
/// `1234.50` → "1 234.50"; with zeros hidden, `1234.00` → "1 234".
pub fn number(minor: i64, digits: u32, f: &Format) -> String {
    let decimals = f.decimals.min(18);
    let value = rescale(minor, digits, decimals);
    let unit = 10i128.pow(decimals);
    let hide = f.hide_zero && value % unit == 0;
    let (int, frac) = (value.abs() / unit, value.abs() % unit);
    let mut out = String::new();
    if value < 0 {
        out.push('-');
    }
    out.push_str(&group(&int.to_string(), &f.thousands_sep));
    if decimals > 0 && !hide {
        out.push_str(&f.dec_point);
        out.push_str(&format!("{frac:0width$}", width = decimals as usize));
    }
    out
}

/// Price by the currency template. A `#` after `&` (`&#8381;`) is part of an HTML entity
/// and is not replaced.
pub fn price(minor: i64, digits: u32, f: &Format) -> String {
    let n = number(minor, digits, f);
    let mut out = String::with_capacity(f.template.len() + n.len());
    let mut prev = None;
    for c in f.template.chars() {
        if c == '#' && prev != Some('&') {
            out.push_str(&n);
        } else {
            out.push(c);
        }
        prev = Some(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rub(dec: &str, sep: &str) -> Format {
        Format {
            template: "# руб.".into(),
            dec_point: dec.into(),
            thousands_sep: sep.into(),
            ..Format::default()
        }
    }

    #[test]
    fn default_format() {
        let f = Format::default();
        assert_eq!(number(123_450, 2, &f), "1 234.50");
        assert_eq!(number(5, 2, &f), "0.05");
        assert_eq!(number(-123_450, 2, &f), "-1 234.50");
        assert_eq!(number(100_000_000, 2, &f), "1 000 000.00");
        assert_eq!(number(12, 0, &f), "12.00");
    }

    #[test]
    fn hide_zero() {
        let f = Format {
            hide_zero: true,
            ..Format::default()
        };
        assert_eq!(number(123_400, 2, &f), "1 234");
        assert_eq!(number(123_450, 2, &f), "1 234.50");
        // The value rounded to the currency's places is whole: zeros are hidden.
        assert_eq!(number(1_234_004, 3, &f), "1 234");
    }

    #[test]
    fn templates() {
        assert_eq!(price(345_670, 2, &rub(",", " ")), "3 456,70 руб.");
        assert_eq!(price(345_670, 2, &rub(",", ".")), "3.456,70 руб.");
        let f = Format {
            template: "&#8381;#".into(),
            ..Format::default()
        };
        assert_eq!(price(123_450, 2, &f), "&#8381;1 234.50");
        let f = Format {
            thousands_sep: "&nbsp;".into(),
            ..Format::default()
        };
        assert_eq!(price(123_450, 2, &f), "1&nbsp;234.50");
    }
}
