//! Parses an SEO template as leniently as 1C-Bitrix:
//! an error in the template does not break the page but gives an empty formula.
//! Everything 1C-Bitrix silently skipped goes into `problems` for `bystrex check`.

/// What an entity field outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attr {
    Name,
    Code,
    PreviewText,
    DetailText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entity {
    This,
    Parent,
    Iblock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FieldRef {
    Attr(Entity, Attr),
    /// Section path from the root: `this.sections.name`.
    Sections,
    /// `this.property.<CODE>`; the code is compared case-insensitively.
    Property(String),
    /// An unknown field or entity: an empty value.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Formula {
    /// `{=}`, `{= …}` (a space after `{=`), a formula without a field or function.
    Empty,
    Field(FieldRef),
    /// Function name in lowercase and arguments.
    Call(String, Vec<Arg>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Arg {
    Formula(Formula),
    Field(FieldRef),
    Str(String),
    /// A number: only digits, as written (`007` stays `007`).
    Num(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Node {
    Text(String),
    Formula(Formula),
}

/// A modifier at the end of the template: `/l` or `/t<c>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Modifier {
    Lower,
    /// Transliteration with a replacement character; `None` means without one.
    Translit(Option<char>),
}

pub(super) const FUNCTIONS: &[&str] = &[
    "upper",
    "lower",
    "ucfirst",
    "ucwords",
    "striptags",
    "translit",
    "concat",
    "limit",
    "contrast",
    "min",
    "max",
    "distinct",
];

/// Splits off the modifier tail: `/` and a sequence of `l` and `t<single-byte character>`
/// at the very end of the template. The leftmost `/` after which the whole tail parses is taken.
pub(super) fn split_modifiers(source: &str) -> (&str, Vec<Modifier>) {
    for (pos, _) in source.match_indices('/') {
        if let Some(mods) = modifiers(&source.as_bytes()[pos + 1..]) {
            if !mods.is_empty() {
                return (&source[..pos], mods);
            }
        }
    }
    (source, Vec::new())
}

fn modifiers(bytes: &[u8]) -> Option<Vec<Modifier>> {
    let prepend = |m: Modifier, mut rest: Vec<Modifier>| {
        rest.insert(0, m);
        rest
    };
    match bytes {
        [] => Some(Vec::new()),
        [b'l', rest @ ..] => modifiers(rest).map(|r| prepend(Modifier::Lower, r)),
        [b't', rest @ ..] => {
            if let [c, tail @ ..] = rest {
                if c.is_ascii() {
                    if let Some(r) = modifiers(tail) {
                        return Some(prepend(Modifier::Translit(Some(char::from(*c))), r));
                    }
                }
            }
            modifiers(rest).map(|r| prepend(Modifier::Translit(None), r))
        }
        _ => None,
    }
}

pub(super) struct Parser<'a> {
    s: &'a str,
    pub(super) problems: Vec<String>,
}

impl<'a> Parser<'a> {
    pub(super) fn new(s: &'a str) -> Self {
        Self {
            s,
            problems: Vec::new(),
        }
    }

    pub(super) fn nodes(&mut self) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut text_start = 0;
        let mut i = 0;
        while let Some(found) = self.s[i..].find("{=") {
            let start = i + found;
            if start > text_start {
                nodes.push(Node::Text(self.s[text_start..start].to_owned()));
            }
            let (formula, end) = self.formula(start + 2);
            nodes.push(Node::Formula(formula));
            i = end;
            text_start = end;
        }
        if text_start < self.s.len() {
            nodes.push(Node::Text(self.s[text_start..].to_owned()));
        }
        nodes
    }

    /// A formula starting at position `start` (right after `{=`).
    /// Returns it and the position after the closing `}` (or the end of the string).
    fn formula(&mut self, start: usize) -> (Formula, usize) {
        let space_first = self.s[start..].starts_with(char::is_whitespace);
        let (items, end) = self.items(start);
        if space_first {
            self.problems
                .push("a space right after \"{=\": the formula gives an empty string".to_owned());
            return (Formula::Empty, end);
        }
        let mut items = items.into_iter();
        let formula = match items.next() {
            Some(Item::Field(field)) => Formula::Field(field),
            Some(Item::Word(name)) => {
                let name = name.to_ascii_lowercase();
                if !FUNCTIONS.contains(&name.as_str()) {
                    self.problems.push(format!(
                        "unknown function \"{name}\": the formula gives an empty string"
                    ));
                }
                let args = items.filter_map(Item::into_arg).collect();
                Formula::Call(name, args)
            }
            _ => Formula::Empty,
        };
        (formula, end)
    }

    fn items(&mut self, start: usize) -> (Vec<Item>, usize) {
        let s = self.s;
        let mut items = Vec::new();
        let mut i = start;
        loop {
            let rest = &s[i..];
            let Some(c) = rest.chars().next() else {
                self.problems.push(
                    "no closing \"}\": the formula runs to the end of the template".to_owned(),
                );
                return (items, i);
            };
            if rest.starts_with("{=") {
                let (formula, end) = self.formula(i + 2);
                items.push(Item::Formula(formula));
                i = end;
            } else if c == '}' {
                return (items, i + 1);
            } else if c == '"' {
                // A string up to the next quote; a bracket before the quote makes the quote a plain character.
                match rest[1..].find(['"', '{', '}']) {
                    Some(p) if rest[1 + p..].starts_with('"') => {
                        items.push(Item::Str(rest[1..1 + p].to_owned()));
                        i += p + 2;
                    }
                    _ => i += 1,
                }
            } else if c.is_ascii_alphanumeric() || c == '_' {
                let len = rest
                    .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.'))
                    .unwrap_or(rest.len());
                let word = &rest[..len];
                items.push(if word.contains('.') {
                    let field = field_ref(word);
                    if field == FieldRef::Unknown {
                        self.problems
                            .push(format!("unknown field \"{word}\": empty string"));
                    }
                    Item::Field(field)
                } else if word.bytes().all(|b| b.is_ascii_digit()) {
                    Item::Num(word.to_owned())
                } else {
                    Item::Word(word.to_owned())
                });
                i += len;
            } else {
                i += c.len_utf8();
            }
        }
    }
}

enum Item {
    Formula(Formula),
    Field(FieldRef),
    Str(String),
    Num(String),
    /// A word without a dot: a function name at the start of the formula, otherwise skipped.
    Word(String),
}

impl Item {
    fn into_arg(self) -> Option<Arg> {
        Some(match self {
            Item::Formula(f) => Arg::Formula(f),
            Item::Field(f) => Arg::Field(f),
            Item::Str(s) => Arg::Str(s),
            Item::Num(n) => Arg::Num(n),
            Item::Word(_) => return None,
        })
    }
}

/// `this.Name`, `parent.code`, `this.parent.Name`, `sections.name`, `this.property.BRAND`.
fn field_ref(word: &str) -> FieldRef {
    let parts: Vec<&str> = word.split('.').collect();
    let lower: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
    let mut i = usize::from(lower.first().is_some_and(|p| p == "this"));
    let mut entity = Entity::This;
    if let Some(next) = lower.get(i) {
        let found = match next.as_str() {
            "parent" => Some(Entity::Parent),
            "iblock" => Some(Entity::Iblock),
            _ => None,
        };
        if let Some(e) = found {
            entity = e;
            i += 1;
        }
    }
    let rest: Vec<&str> = lower[i..].iter().map(String::as_str).collect();
    match (entity, rest.as_slice()) {
        (_, ["name"]) => FieldRef::Attr(entity, Attr::Name),
        (_, ["code"]) => FieldRef::Attr(entity, Attr::Code),
        (_, ["previewtext"]) => FieldRef::Attr(entity, Attr::PreviewText),
        (_, ["detailtext"]) => FieldRef::Attr(entity, Attr::DetailText),
        (Entity::This, ["sections", "name"]) => FieldRef::Sections,
        (Entity::This, ["property", _]) => FieldRef::Property(parts[i + 1].to_owned()),
        _ => FieldRef::Unknown,
    }
}
