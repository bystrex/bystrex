//! Value coercion as in the Bitrix list API:
//! numbers by the leading numeric part of a string, dates only in the site format.

use serde_json::Value;

/// Element field value for comparison: a number (dates in seconds) or a string.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Num(f64),
    Text(String),
}

/// Leading numeric part of a string: `"5abc"` → 5, `"1,2,3"` → 1, `"abc"` → 0.
pub(crate) fn leading_num(text: &str) -> f64 {
    let s = text.trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    end += digits(end);
    if b.get(end) == Some(&b'.') && b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        end += 1 + digits(end + 1);
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exp = digits(end + 1 + sign);
        if exp > 0 {
            end += 1 + sign + exp;
        }
    }
    s[..end].parse().unwrap_or(0.0)
}

/// Condition value as a number; `true` is 1.
pub(crate) fn num(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => leading_num(s),
        Value::Bool(b) => f64::from(u8::from(*b)),
        _ => 0.0,
    }
}

/// Value as a string: numbers as written, `true` is `"1"`, `false` is empty.
pub(crate) fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(true) => "1".into(),
        _ => String::new(),
    }
}

/// An integer from the value if it is whole: IDs and numbers.
pub(crate) fn int(value: &Value) -> Option<i64> {
    let n = num(value);
    (n.fract() == 0.0 && n.abs() < 9.0e15).then_some(n as i64)
}

/// Days since 1970-01-01 in the Gregorian calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn parts(text: &str, seps: &[char]) -> Option<Vec<i64>> {
    text.split(seps)
        .map(|p| {
            (!p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        })
        .collect()
}

fn secs(y: i64, mo: i64, d: i64, time: &[i64]) -> Option<i64> {
    let (h, mi, s) = (
        time.first().copied().unwrap_or(0),
        time.get(1).copied().unwrap_or(0),
        time.get(2).copied().unwrap_or(0),
    );
    let valid = (1..=12).contains(&mo)
        && (1..=31).contains(&d)
        && (0..24).contains(&h)
        && (0..60).contains(&mi)
        && (0..60).contains(&s);
    valid.then(|| days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// A date in the site format `DD.MM.YYYY[ HH:MM[:SS]]` → seconds; anything else gives `None`.
pub(crate) fn site_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, time) = text.split_once(' ').unwrap_or((text, ""));
    let date = parts(date, &['.'])?;
    let [d, m, y] = date[..] else { return None };
    let time = if time.is_empty() {
        Vec::new()
    } else {
        parts(time.trim(), &[':'])?
    };
    (y >= 1000 && time.len() <= 3).then_some(())?;
    secs(y, m, d, &time)
}

/// A date in the site format with a calendar check: `31.02.2026` gives `None`.
pub(crate) fn strict_site_date(text: &str) -> Option<i64> {
    let secs = site_date(text)?;
    let text = text.trim();
    let date = parts(text.split(' ').next().unwrap_or(text), &['.'])?;
    let [d, m, y] = date[..] else { return None };
    (civil_from_days(secs.div_euclid(86_400)) == (y, m, d)).then_some(secs)
}

/// A date from the database (`YYYY-MM-DD[ HH:MM:SS]`, `T` allowed) → seconds.
pub(crate) fn stored_date(text: &str) -> Option<i64> {
    let text = text.trim();
    let head: String = text.chars().take(19).collect();
    let (date, time) = head.split_once([' ', 'T']).unwrap_or((&head, ""));
    let date = parts(date, &['-'])?;
    let [y, m, d] = date[..] else { return None };
    let time = if time.is_empty() {
        Vec::new()
    } else {
        parts(time, &[':'])?
    };
    secs(y, m, d, &time)
}

/// Seconds → `DD.MM.YYYY HH:MM:SS`.
pub(crate) fn format_site(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{d:02}.{m:02}.{y:04} {:02}:{:02}:{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// Seconds → `YYYY-MM-DD HH:MM:SS` (as in the database).
pub(crate) fn format_iso(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// Seconds → `YYYY.MM.DD` (the `CREATED_DATE` field).
pub(crate) fn format_day(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}.{m:02}.{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_dates() {
        assert_eq!(leading_num("5abc"), 5.0);
        assert_eq!(leading_num("1,2,3"), 1.0);
        assert_eq!(leading_num("abc"), 0.0);
        assert_eq!(leading_num(" 5.9"), 5.9);
        assert_eq!(leading_num("1e3x"), 1000.0);
        let at = site_date("31.05.2026").unwrap();
        assert_eq!(Some(at), stored_date("2026-05-31 00:00:00"));
        assert_eq!(Some(at + 61), site_date("31.05.2026 00:01:01"));
        assert_eq!(format_site(at), "31.05.2026 00:00:00");
        assert_eq!(format_iso(at), "2026-05-31 00:00:00");
        assert_eq!(site_date("2026-03-01"), None);
        assert_eq!(site_date("32.01.2026"), None);
    }

    #[test]
    fn strict_dates_check_calendar() {
        assert!(strict_site_date("28.02.2026 10:00").is_some());
        assert!(strict_site_date("29.02.2024").is_some());
        assert_eq!(strict_site_date("31.02.2026"), None);
        assert_eq!(strict_site_date("32.01.2026"), None);
        assert_eq!(strict_site_date("2026-01-01"), None);
    }
}
