//! String comparison as in the Bitrix database:
//! primary-level Unicode collation, so case and diacritics do not matter,
//! `ё` = `е`, `й` ≠ `и`, punctuation and trailing spaces are significant.
//!
//! Order: spaces < punctuation (`_` < `-` < `.` < `(` < `%`) < other
//! symbols < digits < Latin < other letters by code point (Cyrillic).

use std::cmp::Ordering;

/// Characters in Unicode collation table order.
const PUNCT: &str = "\t\n\r \u{a0}_-\u{2010}\u{2013}\u{2014},;:!?.\u{2026}'\u{2018}\u{2019}\"\u{201c}\u{201d}\u{ab}\u{bb}()[]{}\u{a7}\u{b6}@*/\\&#\u{2116}%\u{2030}\u{2020}\u{2021}\u{2022}`\u{b4}^\u{a8}\u{b0}\u{a9}\u{ae}+\u{b1}<=>|~\u{a4}$\u{20ac}\u{20bd}\u{a3}\u{a5}";

const CLASS_PUNCT: u64 = 0;
const CLASS_SYMBOL: u64 = 1;
const CLASS_DIGIT: u64 = 2;
const CLASS_LATIN: u64 = 3;
const CLASS_LETTER: u64 = 4;

fn weight(class: u64, value: u32) -> u64 {
    (class << 32) | u64::from(value)
}

/// A Latin letter with diacritics → base letters.
fn fold_latin(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' => "c",
        'ď' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => "i",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ő' => "o",
        'ř' => "r",
        'ś' | 'š' => "s",
        'ť' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

fn ignorable(c: char) -> bool {
    (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        || matches!(
            c,
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'
        )
}

fn push_weights(c: char, out: &mut Vec<u64>) {
    if ignorable(c) {
        return;
    }
    for lower in c.to_lowercase() {
        if let Some(base) = fold_latin(lower) {
            out.extend(
                base.chars()
                    .map(|b| weight(CLASS_LATIN, u32::from(b) - 0x61)),
            );
            continue;
        }
        let w = match lower {
            'a'..='z' => weight(CLASS_LATIN, u32::from(lower) - 0x61),
            '0'..='9' => weight(CLASS_DIGIT, u32::from(lower) - 0x30),
            'ё' => weight(CLASS_LETTER, u32::from('е')),
            c if c.is_alphanumeric() => weight(CLASS_LETTER, u32::from(c)),
            c => match PUNCT.chars().position(|p| p == c) {
                Some(i) => weight(CLASS_PUNCT, u32::try_from(i).unwrap_or(u32::MAX)),
                None => weight(CLASS_SYMBOL, u32::from(c)),
            },
        };
        out.push(w);
    }
}

/// Collation key of a string: equal keys mean equal strings.
pub(crate) fn key(text: &str) -> Vec<u64> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        push_weights(c, &mut out);
    }
    out
}

pub(crate) fn cmp(a: &[u64], b: &[u64]) -> Ordering {
    a.cmp(b)
}

/// Mask element: `%`, `_` or a character.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Any,
    One,
    W(u64),
}

/// Bitrix mask: `%` is any sequence, `_` is one character.
pub(crate) fn mask(pattern: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    for c in pattern.chars() {
        match c {
            '%' => {
                if out.last() != Some(&Tok::Any) {
                    out.push(Tok::Any);
                }
            }
            '_' => out.push(Tok::One),
            c => {
                buf.clear();
                push_weights(c, &mut buf);
                out.extend(buf.iter().map(|w| Tok::W(*w)));
            }
        }
    }
    out
}

/// Whether a string key matches the whole mask.
pub(crate) fn like(text: &[u64], pattern: &[Tok]) -> bool {
    let (mut t, mut p) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(Tok::Any) => {
                star = Some((p, t));
                p += 1;
            }
            Some(Tok::One) => {
                t += 1;
                p += 1;
            }
            Some(Tok::W(w)) if *w == text[t] => {
                t += 1;
                p += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    p = sp + 1;
                    t = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    pattern[p.min(pattern.len())..]
        .iter()
        .all(|tok| *tok == Tok::Any)
}

/// The key `needle` is a substring of the key `text`.
pub(crate) fn contains(text: &[u64], needle: &[u64]) -> bool {
    needle.is_empty() || text.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lt(a: &str, b: &str) -> bool {
        cmp(&key(a), &key(b)) == Ordering::Less
    }

    #[test]
    fn primary_level() {
        assert_eq!(key("Чёрный"), key("черный"));
        assert_eq!(key("éte"), key("ETE"));
        assert_eq!(key("ß"), key("ss"));
        assert_ne!(key("й"), key("и"));
        assert_ne!(key("a"), key("a "));
        assert!(lt(" ", "_") && lt("_", "-") && lt("-", ".") && lt(".", "("));
        assert!(lt("(", "%") && lt("%", "0") && lt("9", "a") && lt("z", "а"));
        assert!(lt("10", "9") && lt("и", "й") && lt("ъ", "ь") && lt("DS_009", "DS-008"));
    }

    #[test]
    fn masks() {
        assert!(like(&key("Чай зелёный"), &mask("чай%")));
        assert!(like(&key("Кружка большая"), &mask("Кружка_большая")));
        assert!(like(&key("Кружка 50% скидка"), &mask("%50%%")));
        assert!(!like(&key("Кружка 50%"), &mask("50%")));
        assert!(like(&key("abc"), &mask("%")));
        assert!(!like(&key(""), &mask("_")));
        assert!(contains(&key("Чай черный"), &key("ЧЁРН")));
    }
}
