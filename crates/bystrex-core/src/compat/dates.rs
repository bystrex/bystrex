//! Dates in the previous system's form: the site's full format
//! `DD.MM.YYYY HH:MM:SS` and `ACTIVE_DATE_FORMAT` formats with Russian month names.

/// A parsed date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

const MONTHS_GEN: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const MONTHS_NOM: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];
const MONTHS_SHORT: [&str; 12] = [
    "янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
];
const WEEKDAYS: [&str; 7] = [
    "Понедельник",
    "Вторник",
    "Среда",
    "Четверг",
    "Пятница",
    "Суббота",
    "Воскресенье",
];
const WEEKDAYS_SHORT: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

impl DateTime {
    /// A date from the database: `YYYY-MM-DD[ T]HH:MM[:SS]` or `YYYY-MM-DD`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<u32>().ok();
        let year = s.get(0..4)?.parse::<i32>().ok()?;
        if s.get(4..5)? != "-" || s.get(7..8)? != "-" {
            return None;
        }
        let (month, day) = (num(5..7)?, num(8..10)?);
        let (hour, minute, second) = if s.len() >= 16 {
            (num(11..13)?, num(14..16)?, num(17..19).unwrap_or(0))
        } else {
            (0, 0, 0)
        };
        ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        })
    }

    /// A date in the site format `DD.MM.YYYY[ HH:MM[:SS]]`, as entered in search
    /// forms; nonexistent dates (`31.02.2026`) are not accepted.
    pub fn parse_site(s: &str) -> Option<Self> {
        let s = s.trim();
        let (date, time) = s.split_once(' ').unwrap_or((s, ""));
        let mut parts = date.split('.');
        let mut num = |max_len: usize| {
            let p = parts.next()?;
            (!p.is_empty() && p.len() <= max_len && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse::<u32>().ok())
                .flatten()
        };
        let (day, month, year) = (num(2)?, num(2)?, num(4)?);
        if parts.next().is_some() || !(1..=12).contains(&month) || year < 1 {
            return None;
        }
        let year = i32::try_from(year).ok()?;
        if day < 1 || day > days_in_month(year, month) {
            return None;
        }
        let mut clock = [0u32; 3];
        let time = time.trim();
        if !time.is_empty() {
            let pieces: Vec<&str> = time.split(':').collect();
            if !(2..=3).contains(&pieces.len()) {
                return None;
            }
            for (slot, piece) in clock.iter_mut().zip(&pieces) {
                if piece.is_empty() || piece.len() > 2 || !piece.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                *slot = piece.parse().ok()?;
            }
            if clock[0] > 23 || clock[1] > 59 || clock[2] > 59 {
                return None;
            }
        }
        Some(Self {
            year,
            month,
            day,
            hour: clock[0],
            minute: clock[1],
            second: clock[2],
        })
    }

    /// A Unix moment (seconds) to a date in the same time zone as the offset.
    pub fn from_unix(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let rest = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let small = |n: i64| u32::try_from(n).unwrap_or(0);
        Self {
            year: i32::try_from(year).unwrap_or(1970),
            month: small(month),
            day: small(day),
            hour: small(rest / 3600),
            minute: small(rest % 3600 / 60),
            second: small(rest % 60),
        }
    }

    /// Unix seconds for the date, taking it as UTC time.
    pub fn unix(&self) -> i64 {
        let days = days_from_civil(
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        );
        days * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    /// Day of the week: 0 is Monday.
    fn weekday(&self) -> usize {
        // Sakamoto's algorithm: 0 is Sunday.
        const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = if self.month < 3 {
            self.year - 1
        } else {
            self.year
        };
        let m = self.month as usize - 1;
        let d = i32::try_from(self.day).unwrap_or(1);
        let sunday_based = (y + y / 4 - y / 100 + y / 400 + T[m] + d).rem_euclid(7);
        usize::try_from((sunday_based + 6) % 7).unwrap_or(0)
    }

    /// Full format of a Russian site: `08.03.2026 14:05:00`.
    pub fn full(&self) -> String {
        self.format("d.m.Y H:i:s")
    }

    /// Formatting by PHP `date` letters and localized `F`, `f`, `M`, `l`, `D`;
    /// `SHORT` and `FULL` are the site's short and full formats.
    pub fn format(&self, format: &str) -> String {
        match format {
            "" | "SHORT" => return self.format("d.m.Y"),
            "FULL" => return self.full(),
            _ => {}
        }
        let m = self.month as usize - 1;
        let mut out = String::new();
        let mut escaped = false;
        for c in format.chars() {
            if escaped {
                out.push(c);
                escaped = false;
                continue;
            }
            match c {
                '\\' => escaped = true,
                'd' => out.push_str(&format!("{:02}", self.day)),
                'j' => out.push_str(&self.day.to_string()),
                'm' => out.push_str(&format!("{:02}", self.month)),
                'n' => out.push_str(&self.month.to_string()),
                'Y' => out.push_str(&self.year.to_string()),
                'y' => out.push_str(&format!("{:02}", self.year.rem_euclid(100))),
                'H' => out.push_str(&format!("{:02}", self.hour)),
                'G' => out.push_str(&self.hour.to_string()),
                'i' => out.push_str(&format!("{:02}", self.minute)),
                's' => out.push_str(&format!("{:02}", self.second)),
                'F' => out.push_str(MONTHS_GEN[m]),
                'f' => out.push_str(MONTHS_NOM[m]),
                'M' => out.push_str(MONTHS_SHORT[m]),
                'l' => out.push_str(WEEKDAYS[self.weekday()]),
                'D' => out.push_str(WEEKDAYS_SHORT[self.weekday()]),
                c => out.push(c),
            }
        }
        out
    }
}

/// A database date in the site's full format; empty or unrecognized gives `None`.
pub fn full(value: Option<&str>) -> Option<String> {
    value.and_then(DateTime::parse).map(|d| d.full())
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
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
