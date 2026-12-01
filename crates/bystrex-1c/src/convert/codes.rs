//! Symbolic codes and exchange file paths.

use bystrex_core::translit::{translit, Case, Translit};

/// Transliteration profile for 1C properties: up to 50 characters, upper case, `_` as separator.
const PROPERTY: Translit<'static> = Translit {
    max_len: 50,
    case: Case::Upper,
    space: "_",
    other: "_",
    dedupe: true,
};

/// Code from a name using the 1C profile: `Дрели ударные` → `dreli_udarnye`.
/// A code that does not start with a letter gets a leading `_` so it stays
/// a symbolic code; an empty one is taken from the fallback.
pub(crate) fn exchange_code(name: &str, fallback: &str) -> String {
    let meaningful = |c: &String| !c.trim_matches('_').is_empty();
    let code = Some(translit(name, &Translit::EXCHANGE))
        .filter(meaningful)
        .or_else(|| Some(translit(fallback, &Translit::EXCHANGE)).filter(meaningful))
        .unwrap_or_else(|| "item".to_owned());
    if code.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        code
    } else {
        format!("_{code}")
    }
}

/// Property code: `Цвет корпуса` → `TSVET_KORPUSA`, `1 сорт` → `_1_SORT`;
/// a taken code gets `_1`, `_2`, …
pub(crate) fn property_code<'a>(name: &str, taken: impl Fn(&str) -> bool + 'a) -> String {
    let mut base = translit(name, &PROPERTY);
    if base.trim_matches('_').is_empty() {
        base = "PROP".to_owned();
    }
    if !base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        base.insert(0, '_');
    }
    if !taken(&base) {
        return base;
    }
    (1u32..)
        .map(|n| format!("{base}_{n}"))
        .find(|code| !taken(code))
        .unwrap_or(base)
}

/// Path of a picture or file from XML relative to the exchange directory: `import_files/ab/c.jpg`.
/// Absolute paths, `..`, drives and schemes (`C:`, `file:`), leading backslashes,
/// hidden files and control characters are rejected: `None`.
/// After opening, the caller checks again that the real file path
/// (with symlinks resolved) lies inside the exchange directory.
pub fn safe_path(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.len() > 1024
        || raw.starts_with(['/', '\\'])
        || raw.contains(':')
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            p if p.starts_with('.') => return None,
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_codes() {
        let none = |_: &str| false;
        assert_eq!(property_code("Цвет корпуса", none), "TSVET_KORPUSA");
        assert_eq!(property_code("1 сорт", none), "_1_SORT");
        assert_eq!(property_code("!!!", none), "PROP");
        let taken = |c: &str| c == "TSVET" || c == "TSVET_1";
        assert_eq!(property_code("Цвет", taken), "TSVET_2");
        assert!(property_code(&"Длинное название ".repeat(10), none).len() <= 60);
    }

    #[test]
    fn exchange_codes_from_names() {
        assert_eq!(exchange_code("Дрель ", "x"), "drel_");
        assert_eq!(exchange_code("100 мм", "x"), "_100_mm");
        assert_eq!(exchange_code("???", "t-1"), "t_1");
    }

    #[test]
    fn paths_stay_inside_exchange_folder() {
        assert_eq!(
            safe_path("import_files/ab/c.jpg").as_deref(),
            Some("import_files/ab/c.jpg")
        );
        assert_eq!(
            safe_path("import_files\\ab\\c.jpg").as_deref(),
            Some("import_files/ab/c.jpg")
        );
        assert_eq!(safe_path("./a//b.png").as_deref(), Some("a/b.png"));
        for bad in [
            "/etc/passwd",
            "../../config.toml",
            "import_files/../../config.toml",
            "\\\\server\\share\\x.jpg",
            "C:\\Windows\\win.ini",
            "file:///etc/passwd",
            "import_files/.htaccess",
            "a/\u{0}b.jpg",
            "",
            "..",
        ] {
            assert_eq!(safe_path(bad), None, "{bad}");
        }
    }
}
