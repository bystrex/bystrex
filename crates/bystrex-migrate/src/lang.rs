//! Language file `lang/<language>/template.php` (`$MESS["CODE"] = "text";`)
//! → TOML dictionary `lang/<language>.toml`.

use crate::ast::{Expr, Kind};
use crate::emit::Note;
use crate::lex::LexError;
use crate::parse::parse;

/// Concatenation of string literals: `"a" . "b"`.
fn literal(e: &Expr) -> Option<String> {
    match e {
        Expr::Str(s) => Some(s.clone()),
        Expr::Binary(".", a, b) => Some(literal(a)? + &literal(b)?),
        _ => None,
    }
}

/// The file's phrases and notes about lines that are not phrases.
pub fn messages(src: &str) -> Result<(toml::Table, Vec<Note>), LexError> {
    let mut table = toml::Table::new();
    let mut notes = Vec::new();
    for stmt in parse(src)? {
        let found = match &stmt.kind {
            Kind::Html(s) if s.trim().is_empty() => continue,
            Kind::Skip => continue,
            Kind::Expr(Expr::Assign(target, "=", value)) => match &**target {
                Expr::Index(base, Some(key)) if matches!(&**base, Expr::Var(v) if v == "MESS") => {
                    match (&**key, literal(value)) {
                        (Expr::Str(code), Some(text)) => Some((code.clone(), text)),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        };
        match found {
            Some((code, text)) => {
                table.insert(code, toml::Value::String(text));
            }
            None => notes.push(Note {
                line: stmt.line,
                text: format!("not a phrase: {}", crate::calls::short(&stmt.src)),
            }),
        }
    }
    Ok((table, notes))
}

#[cfg(test)]
mod tests {
    use super::messages;

    #[test]
    fn both_key_spellings_and_empty_file() {
        let src = "<?\n$MESS[\"A_B\"] = \"Удалить?\";\n$MESS ['C'] = 'x' . \"y\";\n$x = 1;\n?>";
        let (table, notes) = messages(src).unwrap_or_default();
        assert_eq!(table["A_B"].as_str(), Some("Удалить?"));
        assert_eq!(table["C"].as_str(), Some("xy"));
        assert_eq!(notes.len(), 1);
        let (table, notes) = messages("<?\n?>").unwrap_or_default();
        assert!(table.is_empty() && notes.is_empty());
    }
}
