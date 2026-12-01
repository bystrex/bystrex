//! Cyrillic transliteration the same way the previous system did it:
//! symbolic codes, the 1C exchange and the `translit` SEO function.
//! The expected behavior is the `translit` cases in `fixtures/compat/seo-cases.json`.

/// Case of the result; changed at the very end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    Keep,
}

/// Transliteration settings, the same as in the infoblock "Symbolic code" field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Translit<'a> {
    /// Length limit. Checked after adding each piece,
    /// so a multi-letter replacement may go past the limit (as it did before).
    pub max_len: usize,
    pub case: Case,
    /// What a whitespace character is replaced with.
    pub space: &'a str,
    /// What a character missing from the table is replaced with.
    pub other: &'a str,
    /// "Remove extra": no repeated replacement characters, no replacement of the first
    /// and last character of the string.
    pub dedupe: bool,
}

impl Translit<'static> {
    /// The infoblock "Symbolic code" field: `Привет мир` → `privet-mir`.
    pub const CODE: Self = Self {
        max_len: 100,
        case: Case::Lower,
        space: "-",
        other: "-",
        dedupe: true,
    };

    /// The 1C exchange and transliteration without settings: `Привет, мир!` → `privet_mir`.
    pub const EXCHANGE: Self = Self {
        max_len: 100,
        case: Case::Lower,
        space: "_",
        other: "_",
        dedupe: true,
    };
}

impl<'a> Translit<'a> {
    /// The `translit` SEO function and the `/t<c>` modifier: case is kept,
    /// spaces and other characters are replaced with `replacement` (may be empty).
    pub fn seo(replacement: &'a str) -> Self {
        Self {
            max_len: usize::MAX,
            case: Case::Keep,
            space: replacement,
            other: replacement,
            dedupe: true,
        }
    }
}

/// Lowercase letter → Latin by the previous system's Russian interface table.
/// `None` means the letter is not in the table (including `є`, `ў`, `ß`, Greek letters).
fn map_lower(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' | 'ґ' => "g",
        'д' => "d",
        'е' | 'э' => "e",
        'ё' => "ye",
        'ж' => "zh",
        'з' => "z",
        'и' | 'і' | 'ї' => "i",
        'й' | 'ы' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ю' => "yu",
        'я' => "ya",
        _ => return None,
    })
}

fn put(out: &mut String, len: &mut usize, piece: &str) {
    out.push_str(piece);
    *len += piece.chars().count();
}

pub fn translit(input: &str, opts: &Translit<'_>) -> String {
    let chars: Vec<char> = input.chars().collect();
    let last = chars.len().saturating_sub(1);
    let mut out = String::with_capacity(input.len());
    // Length is counted in result characters.
    let mut len = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        if len >= opts.max_len {
            break;
        }
        if c.is_ascii_alphanumeric() {
            put(&mut out, &mut len, c.encode_utf8(&mut [0; 4]));
        } else if c.is_whitespace() {
            if !(opts.dedupe && (i == 0 || out.ends_with(opts.space))) {
                put(&mut out, &mut len, opts.space);
            }
        } else if let Some(latin) = c.to_lowercase().next().and_then(map_lower) {
            // An uppercase letter gives the whole uppercase form: "Щ" → `SHCH`.
            if c.is_uppercase() {
                put(&mut out, &mut len, &latin.to_ascii_uppercase());
            } else {
                put(&mut out, &mut len, latin);
            }
        } else if !(opts.dedupe && (i == 0 || i == last || out.ends_with(opts.other))) {
            put(&mut out, &mut len, opts.other);
        }
    }
    match opts.case {
        Case::Lower => out.to_lowercase(),
        Case::Upper => out.to_uppercase(),
        Case::Keep => out,
    }
}

/// A symbolic code from the name, as in the infoblock "Symbolic code" field.
pub fn slug(input: &str) -> String {
    translit(input, &Translit::CODE)
}

#[cfg(test)]
mod tests;

/// Settings of the infoblock "Symbolic code" field (`code_translit` in the schema):
/// transliterating the name when adding an element and the "generate code" action.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodeSettings {
    /// Result length: 1..=255, otherwise 100 (above 255 gives 255).
    pub max_len: usize,
    /// Case: `L` is lower, `U` is upper, empty means as is.
    pub case: String,
    /// Space replacement; one character.
    pub space: String,
    /// Replacement of other characters; one character.
    pub other: String,
    /// Remove extra replacement characters.
    pub dedupe: bool,
}

impl Default for CodeSettings {
    fn default() -> Self {
        Self {
            max_len: 100,
            case: "L".into(),
            space: "-".into(),
            other: "-".into(),
            dedupe: true,
        }
    }
}

/// Replacement character: the first character if it is safe in an address; otherwise empty.
fn replacement(text: &str) -> String {
    text.chars()
        .next()
        .filter(|c| c.is_ascii_alphanumeric() || "-_.~".contains(*c))
        .map(String::from)
        .unwrap_or_default()
}

impl CodeSettings {
    /// Allowed values, normalized as the previous system does; replacements are
    /// only characters safe in an address.
    pub fn normalized(&self) -> Self {
        Self {
            max_len: match self.max_len {
                0 => 100,
                n => n.min(255),
            },
            case: match self.case.as_str() {
                "U" | "" => self.case.clone(),
                _ => "L".into(),
            },
            space: replacement(&self.space),
            other: replacement(&self.other),
            dedupe: self.dedupe,
        }
    }

    /// A symbolic code from the name.
    pub fn code(&self, name: &str) -> String {
        let s = self.normalized();
        let case = match s.case.as_str() {
            "U" => Case::Upper,
            "" => Case::Keep,
            _ => Case::Lower,
        };
        translit(
            name,
            &Translit {
                max_len: s.max_len,
                case,
                space: &s.space,
                other: &s.other,
                dedupe: s.dedupe,
            },
        )
    }
}

#[cfg(test)]
mod code_settings_tests {
    use super::*;

    #[test]
    fn settings_are_normalized_and_applied() {
        let d = CodeSettings::default();
        assert_eq!(d.code("Привет мир"), "privet-mir");
        let s = CodeSettings {
            max_len: 0,
            case: "x".into(),
            space: "/".into(),
            other: "__".into(),
            dedupe: true,
        };
        let n = s.normalized();
        assert_eq!((n.max_len, n.case.as_str()), (100, "L"));
        assert_eq!((n.space.as_str(), n.other.as_str()), ("", "_"));
        let upper = CodeSettings {
            max_len: 5,
            case: "U".into(),
            space: "_".into(),
            ..CodeSettings::default()
        };
        assert_eq!(upper.code("Новый год"), "NOVYY");
        let big = CodeSettings {
            max_len: 10_000,
            ..CodeSettings::default()
        };
        assert_eq!(big.normalized().max_len, 255);
    }
}
