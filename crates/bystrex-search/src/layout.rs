//! A query typed in the wrong keyboard layout: "ghbdtn" → "привет", "руддщ" → "hello".
//!
//! The string is remapped by key position if in its own layout it does not
//! look like words of the language and the remapped one does. Words shorter
//! than three letters and strings without letters are not remapped. Cases are
//! `layout-guess` in `fixtures/compat/search-cases.json`.

const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.`QWERTYUIOPASDFGHJKLZXCVBNM";
const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбюёЙЦУКЕНГШЩЗФЫВАПРОЛДЯЧСМИТЬ";

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    En,
    Ru,
}

/// The remapped query, or `None` if the layout is right.
pub fn guess_layout(query: &str) -> Option<String> {
    let lang = script(query)?;
    let converted = convert(query, lang);
    let target = match lang {
        Lang::En => Lang::Ru,
        Lang::Ru => Lang::En,
    };
    let long = |text: &str| words(text).iter().any(|w| w.chars().count() >= 3);
    (long(query) && implausible(query, lang) && !implausible(&converted, target))
        .then_some(converted)
}

/// Language of the string's letters; mixed alphabets and strings without letters give `None`.
fn script(text: &str) -> Option<Lang> {
    let mut lang = None;
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        let this = if c.is_ascii_alphabetic() {
            Lang::En
        } else if RU.contains(c) {
            Lang::Ru
        } else {
            return None;
        };
        if lang.is_some_and(|l| l != this) {
            return None;
        }
        lang = Some(this);
    }
    lang
}

fn convert(text: &str, from: Lang) -> String {
    let (src, dst): (Vec<char>, Vec<char>) = match from {
        Lang::En => (EN.chars().collect(), RU.chars().collect()),
        Lang::Ru => (RU.chars().collect(), EN.chars().collect()),
    };
    let chars: Vec<char> = text.chars().collect();
    let letter = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|c| c.is_alphabetic())
    };
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let Some(at) = src.iter().position(|&s| s == c) else {
                return c;
            };
            // Punctuation counts as letters only next to a letter.
            if !c.is_alphabetic() && !letter(i.checked_sub(1)) && !letter(Some(i + 1)) {
                return c;
            }
            dst.get(at).copied().unwrap_or(c)
        })
        .collect()
}

/// Words of the string (only letters and key symbols inside a word), lowercased.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphabetic() || "[];',.`".contains(c)))
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase())
        .filter(|w| w.chars().any(char::is_alphabetic))
        .collect()
}

fn implausible(text: &str, lang: Lang) -> bool {
    words(text)
        .iter()
        .filter(|w| w.chars().count() >= 3)
        .any(|w| match lang {
            Lang::En => bad_english(w),
            Lang::Ru => bad_russian(w),
        })
}

fn consonant_runs(word: &[char], vowel: impl Fn(char) -> bool) -> (usize, usize) {
    let initial = word.iter().take_while(|&&c| !vowel(c)).count();
    let mut longest = 0;
    let mut run = 0;
    for &c in word {
        run = if vowel(c) { 0 } else { run + 1 };
        longest = longest.max(run);
    }
    (initial, longest)
}

fn bad_english(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    if chars.iter().any(|c| !c.is_ascii_alphabetic()) {
        return true;
    }
    let (initial, longest) = consonant_runs(&chars, |c| "aeiouy".contains(c));
    initial == chars.len() || initial >= 4 || longest >= 6
}

fn bad_russian(word: &str) -> bool {
    let chars: Vec<char> = word.chars().collect();
    let vowel = |c: char| "аеёиоуыэюя".contains(c);
    let (initial, longest) = consonant_runs(&chars, |c| vowel(c) || "ьъй".contains(c));
    if initial == chars.len() || longest >= 5 {
        return true;
    }
    if chars.first().is_some_and(|&c| "ьъы".contains(c)) {
        return true;
    }
    chars.windows(2).any(|pair| {
        let (a, b) = (pair[0], pair[1]);
        (vowel(a) && "ьъы".contains(b))
            || ("ьъ".contains(a) && "ьъй".contains(b))
            || ("жшчщ".contains(a) && b == 'ы')
            || ("чщ".contains(a) && b == 'я')
            || (b == 'щ' && !vowel(a) && !"рнсжьъй".contains(a))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_short_and_mixed() {
        assert_eq!(guess_layout("ok"), None);
        assert_eq!(guess_layout("ghbdtn мир"), None);
        assert_eq!(guess_layout("jlt;lf").as_deref(), Some("одежда"));
    }
}
