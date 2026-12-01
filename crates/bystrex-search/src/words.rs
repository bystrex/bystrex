//! Splitting text into words and stems, the same way for the index and the query.
//!
//! A word is letters, digits and hyphens; everything else separates words. A word is
//! upper-cased, "Ё" becomes "Е", and the length is capped at 50 characters.

use tantivy::tokenizer::{Token, TokenStream, Tokenizer};

use crate::stem::{is_stop, stems};

/// A longer word is truncated.
const MAX_WORD: usize = 50;

pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-'
}

/// A word in search form: upper case, "Ё" → "Е", at most 50 characters.
pub(crate) fn canonical(word: &str) -> String {
    word.chars()
        .take(MAX_WORD)
        .flat_map(char::to_uppercase)
        .map(|c| if c == 'Ё' { 'Е' } else { c })
        .collect()
}

/// Text words with byte boundaries.
pub(crate) fn split(text: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    let mut start = None;
    let mut chars = text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')));
    std::iter::from_fn(move || {
        for (i, c) in chars.by_ref() {
            match (start, is_word_char(c)) {
                (None, true) => start = Some(i),
                (Some(s), false) => {
                    start = None;
                    return Some((s, i, &text[s..i]));
                }
                _ => {}
            }
        }
        None
    })
}

/// Stems of a word without stop words and repeats.
pub fn word_stems(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for stem in stems(&canonical(word)) {
        if !is_stop(&stem) && !out.contains(&stem) {
            out.push(stem);
        }
    }
    out
}

/// Word stems for the index: a hyphenated word also gets the stems of its parts,
/// so "разработчик" finds "Rust-разработчик" (Bitrix does not find it).
fn index_stems(word: &str) -> Vec<String> {
    let mut out = word_stems(word);
    if word.contains('-') {
        for part in word.split('-').filter(|p| !p.is_empty()) {
            for stem in word_stems(part) {
                if !out.contains(&stem) {
                    out.push(stem);
                }
            }
        }
    }
    out
}

/// Text stems with counts, in order of first appearance.
pub fn text_stems(text: &str) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    for (_, _, word) in split(text) {
        for stem in stems(&canonical(word)) {
            if is_stop(&stem) {
                continue;
            }
            match out.iter_mut().find(|(s, _)| *s == stem) {
                Some((_, count)) => *count += 1,
                None => out.push((stem, 1)),
            }
        }
    }
    out
}

/// Index tokenizer: word stems; several stems of one word share a position.
#[derive(Clone, Default)]
pub(crate) struct StemTokenizer;

/// Phrase tokenizer: whole words, without stems or stop words.
#[derive(Clone, Default)]
pub(crate) struct RawTokenizer;

pub(crate) struct Tokens {
    tokens: Vec<Token>,
    next: usize,
}

impl Tokens {
    fn new(text: &str, stem: bool) -> Self {
        let mut tokens = Vec::new();
        for (position, (from, to, word)) in split(text).enumerate() {
            let forms = if stem {
                index_stems(word)
            } else {
                vec![canonical(word)]
            };
            // The index is lowercase, so Tantivy finds snippet highlights.
            for text in forms.iter().map(|f| f.to_lowercase()) {
                tokens.push(Token {
                    offset_from: from,
                    offset_to: to,
                    position,
                    text,
                    position_length: 1,
                });
            }
        }
        Self { tokens, next: 0 }
    }
}

impl TokenStream for Tokens {
    fn advance(&mut self) -> bool {
        self.next += 1;
        self.next <= self.tokens.len()
    }

    fn token(&self) -> &Token {
        &self.tokens[self.next.saturating_sub(1)]
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.tokens[self.next.saturating_sub(1)]
    }
}

impl Tokenizer for StemTokenizer {
    type TokenStream<'a> = Tokens;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Tokens {
        Tokens::new(text, true)
    }
}

impl Tokenizer for RawTokenizer {
    type TokenStream<'a> = Tokens;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Tokens {
        Tokens::new(text, false)
    }
}
