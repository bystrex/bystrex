//! Stem of a Russian word, as in 1C-Bitrix search (a variant of the Porter stemmer).
//!
//! Behaviour is aligned with the table in `fixtures/compat/search-cases.json`
//! (case `stem-words`).

/// Stems that go into neither the index nor the query.
const STOP: &[&str] = &[
    "БЕЗ",
    "БЫ",
    "БЫЛ",
    "БЫТ",
    "ВАМ",
    "ВАШ",
    "ВО",
    "ВОТ",
    "ВСЕ",
    "ВЫ",
    "ГДЕ",
    "ДА",
    "ДАЖ",
    "ДЛЯ",
    "ДО",
    "ЕГ",
    "ЕСЛ",
    "ЕСТ",
    "ЕЩ",
    "ЖЕ",
    "ЗА",
    "ИЗ",
    "ИЛИ",
    "ИМ",
    "ИХ",
    "КАК",
    "КОГД",
    "КТО",
    "ЛИ",
    "ЛИБ",
    "МЕН",
    "МНЕ",
    "МО",
    "МЫ",
    "НА",
    "НАД",
    "НЕ",
    "НЕТ",
    "НИ",
    "НО",
    "НУ",
    "ОБ",
    "ОН",
    "ОТ",
    "ОЧЕН",
    "ПО",
    "ПОД",
    "ПРИ",
    "ПРО",
    "САМ",
    "СЕБ",
    "СВО",
    "ТАК",
    "ТАМ",
    "ТЕБ",
    "ТО",
    "ТОЖ",
    "ТОЛЬК",
    "ТУТ",
    "ТЫ",
    "УЖ",
    "ХОТ",
    "ЧЕГ",
    "ЧЕМ",
    "ЧТО",
    "ЧТОБ",
    "ЭТ",
    "ЭТОТ",
    "QUOTE",
    "HTTP",
    "WWW",
    "RU",
    "IMG",
    "GIF",
];

/// Words that are not stemmed (or are replaced whole).
const EXCEPTIONS: &[(&str, &str)] = &[
    ("БЕЗЕ", "БЕЗЕ"),
    ("БЫЛЬ", "БЫЛЬ"),
    ("МЕНЮ", "МЕНЮ"),
    ("ГРАНАТ", "ГРАНАТ"),
    ("ГРАНИТ", "ГРАНИТ"),
    ("ТЕРМИНАЛ", "ТЕРМИНАЛ"),
    ("ИЛИ", "ИЛИ"),
    ("РУКАВ", "РУКАВ"),
    ("ПРИЕМ", "ПРИЕМ"),
    ("ОХРАНА", "ОХРАН"),
    ("ОХРАНЫ", "ОХРАН"),
    ("ЗАЖИМ", "ЗАЖИМ"),
];

const PERFECTIVE_1: &[&str] = &["ВШИСЬ", "ВШИ", "В"];
const PERFECTIVE_2: &[&str] = &["ЫВШИСЬ", "ИВШИСЬ", "ЫВШИ", "ИВШИ", "ЫВ", "ИВ"];
const REFLEXIVE: &[&str] = &["СЯ", "СЬ"];
const ADJECTIVE: &[&str] = &[
    "ЕЕ", "ИЕ", "ЫЕ", "ОЕ", "ИМИ", "ЫМИ", "ЕЙ", "ИЙ", "ЫЙ", "ОЙ", "ЕМ", "ИМ", "ЫМ", "ОМ", "ЕГО",
    "ОГО", "ЕМУ", "ОМУ", "ИХ", "ЫХ", "УЮ", "ЮЮ", "АЯ", "ЯЯ", "ОЮ", "ЕЮ",
];
const PARTICIPLE_1: &[&str] = &["ЕМ", "НН", "ВШ", "ЮЩ", "Щ"];
const PARTICIPLE_2: &[&str] = &["ИВШ", "ЫВШ", "УЮЩ"];
const VERB_1: &[&str] = &[
    "ННО", "ЕТЕ", "ЙТЕ", "ЕШЬ", "ЛА", "НА", "ЛИ", "ЕМ", "ЛО", "НО", "ЕТ", "ЮТ", "НЫ", "ТЬ", "Й",
    "Л", "Н",
];
const VERB_2: &[&str] = &[
    "ЕЙТЕ", "УЙТЕ", "ИЛА", "ЫЛА", "ЕНА", "ИТЕ", "ИЛИ", "ЫЛИ", "ИЛО", "ЫЛО", "ЕНО", "УЕТ", "УЮТ",
    "ЕНЫ", "ИТЬ", "ЫТЬ", "ИШЬ", "ЕЙ", "УЙ", "ИЛ", "ЫЛ", "ИМ", "ЫМ", "ЕН", "ЯТ", "ИТ", "ЫТ", "УЮ",
    "Ю",
];
const NOUN: &[&str] = &[
    "ИЯМИ", "ИЯХ", "ИЕМ", "ИЯМ", "АМИ", "ЯМИ", "ЬЯ", "ИЯ", "ЬЮ", "ИЮ", "ЯХ", "АХ", "ОМ", "АМ",
    "ЕМ", "ЯМ", "ИЙ", "ОЙ", "ЕЙ", "ИЕЙ", "ИИ", "ЕИ", "ЬЕ", "ИЕ", "ОВ", "ЕВ", "Ю", "Ь", "Ы", "У",
    "О", "Й", "И", "Е", "Я", "А",
];
/// Case endings of surnames in -ОВ/-ЕВ: such words have several stems.
const SURNAME_CASES: &[&str] = &["ОВА", "ОВУ", "ОВЫМ", "ОВЕ", "ЕВА", "ЕВУ", "ЕВЫМ", "ЕВЕ"];

fn is_vowel(c: char) -> bool {
    matches!(c, 'А' | 'Е' | 'И' | 'О' | 'У' | 'Ы' | 'Э' | 'Ю' | 'Я')
}

fn is_russian(c: char) -> bool {
    matches!(c, 'А'..='Я' | 'Ё')
}

/// A stop-word stem or one shorter than two characters: goes into neither the index nor the query.
pub fn is_stop(stem: &str) -> bool {
    stem.chars().count() < 2 || STOP.contains(&stem)
}

/// Upper-case word stem (Ё is already replaced with Е).
pub fn stem(word: &str) -> String {
    if !word.chars().any(is_vowel) {
        return word.to_owned();
    }
    if let Some((_, to)) = EXCEPTIONS.iter().find(|(from, _)| *from == word) {
        return (*to).to_owned();
    }
    let chars: Vec<char> = word.chars().collect();
    let Some(first) = chars.iter().position(|&c| is_vowel(c)) else {
        return word.to_owned();
    };
    let head: String = chars[..=first].iter().collect();
    let mut rv: Vec<char> = chars[first + 1..].to_vec();
    let r2 = r2_start(&chars).map_or(usize::MAX, |p| p.saturating_sub(first + 1));

    if !cut_after_a(&mut rv, PERFECTIVE_1) && !cut(&mut rv, PERFECTIVE_2) {
        cut(&mut rv, REFLEXIVE);
        let _ = adjectival(&mut rv)
            || cut_after_a(&mut rv, VERB_1)
            || cut(&mut rv, VERB_2)
            || cut(&mut rv, NOUN);
    }
    if rv.last() == Some(&'И') {
        rv.pop();
    }
    for ending in ["ОСТЬ", "ОСТ"] {
        let n = ending.chars().count();
        if ends_with(&rv, ending) && rv.len() - n >= r2 {
            rv.truncate(rv.len() - n);
            break;
        }
    }
    if !cut(&mut rv, &["ЕЙШЕ", "ЕЙШ"]) && rv.last() == Some(&'Ь') {
        rv.pop();
    }
    if ends_with(&rv, "НН") {
        rv.pop();
    }
    head + &rv.iter().collect::<String>()
}

/// All stems of a word: words in -ОВ/-ЕВ and their case forms have several.
pub fn stems(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    let cyrillic = chars.iter().all(|&c| is_russian(c) || c == '-');
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| out.push(s);
    if cyrillic && chars.len() > 2 && (word.ends_with("ОВ") || word.ends_with("ЕВ")) {
        push(stem(&format!("{word}А")));
        push(stem(word));
        push(stem(&chars[..chars.len() - 2].iter().collect::<String>()));
    } else if let Some(ending) = SURNAME_CASES
        .iter()
        .filter(|_| cyrillic)
        .find(|e| word.ends_with(*e) && chars.len() > e.chars().count())
    {
        let base_len = chars.len() - ending.chars().count() + 2;
        push(stem(word));
        push(stem(&chars[..base_len].iter().collect::<String>()));
    } else {
        push(stem(word));
    }
    out
}

/// Start of the R2 region (character index): the second region after a vowel-consonant pair.
fn r2_start(chars: &[char]) -> Option<usize> {
    let after = |from: usize| {
        (from + 1..chars.len())
            .find(|&i| !is_vowel(chars[i]) && is_vowel(chars[i - 1]))
            .map(|i| i + 1)
    };
    after(0).and_then(|r1| if r1 == 0 { None } else { after(r1) })
}

fn ends_with(rv: &[char], ending: &str) -> bool {
    let n = ending.chars().count();
    rv.len() >= n && rv[rv.len() - n..].iter().copied().eq(ending.chars())
}

/// Strips the longest ending from the list.
fn cut(rv: &mut Vec<char>, endings: &[&str]) -> bool {
    let best = endings
        .iter()
        .filter(|e| ends_with(rv, e))
        .map(|e| e.chars().count())
        .max();
    if let Some(n) = best {
        rv.truncate(rv.len() - n);
    }
    best.is_some()
}

/// Strips an ending preceded by А or Я (the letter itself stays).
fn cut_after_a(rv: &mut Vec<char>, endings: &[&str]) -> bool {
    let best = endings
        .iter()
        .filter(|e| {
            let n = e.chars().count();
            ends_with(rv, e) && rv.len() > n && matches!(rv[rv.len() - n - 1], 'А' | 'Я')
        })
        .map(|e| e.chars().count())
        .max();
    if let Some(n) = best {
        rv.truncate(rv.len() - n);
    }
    best.is_some()
}

/// An adjective ending together with the participle before it.
fn adjectival(rv: &mut Vec<char>) -> bool {
    if !cut(rv, ADJECTIVE) {
        return false;
    }
    if !cut_after_a(rv, PARTICIPLE_1) {
        cut(rv, PARTICIPLE_2);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surnames_have_several_stems() {
        assert_eq!(stems("ИВАНОВ"), ["ИВАНОВ", "ИВАН", "ИВА"]);
        assert_eq!(stems("ТЕЛЕФОНОВ"), ["ТЕЛЕФОНОВ", "ТЕЛЕФОН", "ТЕЛЕФОН"]);
        assert!(is_stop("ЭТ") && is_stop("Я") && !is_stop("ТОТ"));
    }
}
