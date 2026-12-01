//! `bystrex migrate plugin`: parsing the site's PHP without executing it.
//! Finds event subscriptions, Bitrix API calls, included files and places
//! that cannot be migrated mechanically; a draft JS plugin is written from them.

use std::collections::HashMap;
use std::ops::Range;

use serde::Serialize;

use crate::lex::{self, StrPart, Tok, Token};
use crate::plugin_api::{self as api, SQL};

mod handlers;

/// Source size limit: the file is untrusted input.
pub const MAX_SOURCE: usize = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("file larger than {} MB", MAX_SOURCE / 1024 / 1024)]
    TooLarge,
    #[error("PHP not parsed: {0}")]
    Lex(#[from] lex::LexError),
}

/// What the handler is: a function, a class method or a closure.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Function { name: String },
    Method { class: String, method: String },
    Closure,
    Unknown { text: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct Handler {
    pub line: usize,
    pub module: String,
    pub event: String,
    pub target: Target,
    /// Bystrex event; `None` means there is no equivalent.
    pub bystrex: Option<&'static str>,
    /// Source of the handler body, if it is found in this file.
    #[serde(skip)]
    pub body: Option<Range<usize>>,
    /// Name of the first parameter: `&$arFields` → `arFields`.
    pub param: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub line: usize,
    pub php: String,
    /// The same in the JS plugin; `None` means the API layer does not have it.
    pub js: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Blocker {
    pub line: usize,
    pub what: &'static str,
    pub code: String,
    pub instead: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct Include {
    pub line: usize,
    pub code: String,
}

/// File analysis.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Analysis {
    pub handlers: Vec<Handler>,
    pub calls: Vec<Call>,
    pub blockers: Vec<Blocker>,
    pub includes: Vec<Include>,
}

struct Decl {
    class: Option<String>,
    name: String,
    range: Range<usize>,
    param: Option<String>,
}

/// Parses a site PHP file.
pub fn analyze(src: &str) -> Result<Analysis, PluginError> {
    if src.len() > MAX_SOURCE {
        return Err(PluginError::TooLarge);
    }
    let toks: Vec<Token> = lex::tokens(src)?
        .into_iter()
        .filter(|t| !matches!(t.tok, Tok::Html(_) | Tok::Close | Tok::OpenEcho))
        .collect();
    let pairs = pairs(&toks);
    let mut walk = Walk {
        src,
        toks: &toks,
        pairs: &pairs,
        aliases: HashMap::new(),
        decls: Vec::new(),
        classes: Vec::new(),
        out: Analysis::default(),
    };
    walk.run();
    let Walk { decls, mut out, .. } = walk;
    for handler in &mut out.handlers {
        let decl = decls.iter().find(|d| match &handler.target {
            Target::Function { name } => d.class.is_none() && d.name.eq_ignore_ascii_case(name),
            Target::Method { class, method } => {
                d.name.eq_ignore_ascii_case(method)
                    && d.class.as_deref().is_some_and(|c| same_class(c, class))
            }
            _ => false,
        });
        if let Some(decl) = decl {
            handler.body = Some(decl.range.clone());
            handler.param = decl.param.clone().unwrap_or_else(|| handler.param.clone());
        }
    }
    Ok(out)
}

fn same_class(declared: &str, used: &str) -> bool {
    let last = |s: &str| s.rsplit('\\').next().unwrap_or(s).to_owned();
    last(declared).eq_ignore_ascii_case(&last(used))
}

/// Bracket pairs `( [ {`: opening index → closing index. No recursion.
fn pairs(toks: &[Token]) -> HashMap<usize, usize> {
    let mut stack = Vec::new();
    let mut out = HashMap::new();
    for (i, t) in toks.iter().enumerate() {
        match t.tok {
            Tok::Punct("(" | "[" | "{") => stack.push(i),
            Tok::Punct(")" | "]" | "}") => {
                if let Some(open) = stack.pop() {
                    out.insert(open, i);
                }
            }
            _ => {}
        }
    }
    out
}

struct Walk<'a> {
    src: &'a str,
    toks: &'a [Token],
    pairs: &'a HashMap<usize, usize>,
    aliases: HashMap<String, String>,
    decls: Vec<Decl>,
    /// Open classes: name and the index of the body's closing brace.
    classes: Vec<(String, usize)>,
    out: Analysis,
}

fn lit(t: &Token) -> Option<&str> {
    match &t.tok {
        Tok::Str(parts) => match parts.as_slice() {
            [StrPart::Lit(s)] => Some(s),
            [] => Some(""),
            _ => None,
        },
        _ => None,
    }
}

impl Walk<'_> {
    fn tok(&self, i: usize) -> Option<&Tok> {
        self.toks.get(i).map(|t| &t.tok)
    }

    fn ident(&self, i: usize) -> Option<&str> {
        match self.tok(i) {
            Some(Tok::Ident(s)) => Some(s),
            _ => None,
        }
    }

    fn is(&self, i: usize, p: &str) -> bool {
        matches!(self.tok(i), Some(Tok::Punct(q)) if *q == p)
    }

    /// Source text of tokens `from..to` (inclusive), on one line.
    fn text(&self, from: usize, to: usize) -> String {
        let (Some(a), Some(b)) = (self.toks.get(from), self.toks.get(to)) else {
            return String::new();
        };
        let raw = self.src.get(a.start..b.end).unwrap_or_default();
        let one: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        one.chars().take(160).collect()
    }

    /// Fully qualified class name, taking `use` into account.
    fn resolve(&self, name: &str) -> String {
        if let Some(full) = name.strip_prefix('\\') {
            return full.to_owned();
        }
        let (head, tail) = name.split_once('\\').unwrap_or((name, ""));
        match self.aliases.get(&head.to_ascii_lowercase()) {
            Some(full) if tail.is_empty() => full.clone(),
            Some(full) => format!("{full}\\{tail}"),
            None => name.to_owned(),
        }
    }

    fn declared_class(&self, name: &str) -> bool {
        self.decls
            .iter()
            .any(|d| d.class.as_deref().is_some_and(|c| same_class(c, name)))
            || self.classes.iter().any(|(c, _)| same_class(c, name))
    }

    fn run(&mut self) {
        for i in 0..self.toks.len() {
            self.classes.retain(|(_, end)| *end > i);
            let line = self.toks[i].line;
            let prev_member = i > 0 && (self.is(i - 1, "->") || self.is(i - 1, "::"));
            match self.tok(i).cloned() {
                Some(Tok::Ident(word)) => {
                    let lower = word.to_ascii_lowercase();
                    match lower.as_str() {
                        "use" if self.classes.is_empty() && !self.is(i + 1, "(") => self.use_(i),
                        "class" | "trait" | "interface" if !prev_member => self.class(i),
                        "function" => self.function(i),
                        "include" | "require" | "include_once" | "require_once" => {
                            let end = (i..self.toks.len()).find(|&j| self.is(j, ";")).unwrap_or(i);
                            let code = self.text(i, end);
                            self.out.includes.push(Include { line, code });
                        }
                        "new" => self.new_(i),
                        _ if self.is(i + 1, "::") && !prev_member => self.static_call(i),
                        _ if self.is(i + 1, "(") && !prev_member && !self.after_decl(i) => {
                            self.function_call(i, &word);
                        }
                        "addeventhandler" if self.is(i + 1, "(") && prev_member => {
                            self.handler(i);
                        }
                        _ => {}
                    }
                }
                Some(Tok::Var(v)) if v == "DB" && self.is(i + 1, "->") => {
                    self.block(i, "direct SQL", SQL, i + 2);
                }
                Some(Tok::Var(v)) if v == "APPLICATION" && self.is(i + 1, "->") => {
                    if let Some(m) = self.ident(i + 2).map(str::to_owned) {
                        self.call(i, format!("$APPLICATION->{m}"));
                    }
                }
                _ => {}
            }
        }
    }

    fn after_decl(&self, i: usize) -> bool {
        i > 0
            && matches!(self.ident(i - 1), Some(w) if w.eq_ignore_ascii_case("function") || w.eq_ignore_ascii_case("new"))
    }

    fn use_(&mut self, i: usize) {
        let mut j = i + 1;
        if matches!(self.ident(j), Some(w) if w.eq_ignore_ascii_case("function") || w.eq_ignore_ascii_case("const"))
        {
            return;
        }
        while let Some(name) = self.ident(j).map(str::to_owned) {
            let full = name.trim_start_matches('\\').to_owned();
            let mut alias = full.rsplit('\\').next().unwrap_or(&full).to_owned();
            j += 1;
            if matches!(self.ident(j), Some(w) if w.eq_ignore_ascii_case("as")) {
                if let Some(a) = self.ident(j + 1) {
                    alias = a.to_owned();
                }
                j += 2;
            }
            self.aliases.insert(alias.to_ascii_lowercase(), full);
            if !self.is(j, ",") {
                break;
            }
            j += 1;
        }
    }

    fn class(&mut self, i: usize) {
        let Some(name) = self.ident(i + 1).map(str::to_owned) else {
            return;
        };
        let open = (i..self.toks.len()).find(|&j| self.is(j, "{") || self.is(j, ";"));
        if let Some(end) = open.and_then(|o| self.pairs.get(&o)) {
            self.classes.push((name, *end));
        }
    }

    fn function(&mut self, i: usize) {
        let Some(name) = self.ident(i + 1).map(str::to_owned) else {
            return;
        };
        let Some(&params_end) = self
            .is(i + 2, "(")
            .then(|| self.pairs.get(&(i + 2)))
            .flatten()
        else {
            return;
        };
        let Some(open) =
            (params_end..self.toks.len()).find(|&j| self.is(j, "{") || self.is(j, ";"))
        else {
            return;
        };
        let Some(&end) = self.pairs.get(&open) else {
            return;
        };
        let param = (i + 3..params_end).find_map(|j| match self.tok(j) {
            Some(Tok::Var(v)) => Some(v.clone()),
            _ => None,
        });
        // From the start of the line: `public static` modifiers and indentation go into the draft too.
        let start = self.toks[i].start;
        let line_start = self.src[..start].rfind('\n').map_or(0, |p| p + 1);
        let range = line_start..self.toks[end].end;
        let class = self.classes.last().map(|(c, _)| c.clone());
        self.decls.push(Decl {
            class,
            name,
            range,
            param,
        });
    }

    fn new_(&mut self, i: usize) {
        let Some(class) = self.ident(i + 1).map(|c| self.resolve(c)) else {
            return;
        };
        let name = format!("new {class}");
        if let Some((what, instead)) = api::blocker(&name) {
            self.block(i, what, instead, i + 1);
        } else if api::js_name(&name).is_some() || api::looks_bitrix(&class) {
            self.call(i, name);
        }
    }

    fn static_call(&mut self, i: usize) {
        let (Some(class), Some(method)) = (self.ident(i), self.ident(i + 2)) else {
            return;
        };
        if !self.is(i + 3, "(") {
            return;
        }
        let class = self.resolve(class);
        let method = method.to_owned();
        let lower = class.to_ascii_lowercase();
        if ["self", "static", "parent"].contains(&lower.as_str()) || self.declared_class(&class) {
            return;
        }
        let php = format!("{class}::{method}");
        if php.eq_ignore_ascii_case("Bitrix\\Main\\EventManager::getInstance") {
            self.call(i, php);
            return;
        }
        if api::js_name(&php).is_some() || api::looks_bitrix(&class) {
            self.call(i, php);
        }
    }

    fn function_call(&mut self, i: usize, name: &str) {
        if name.eq_ignore_ascii_case("AddEventHandler") {
            self.call(i, "AddEventHandler".to_owned());
            self.handler(i);
        } else if let Some((what, instead)) = api::blocker(name) {
            self.block(i, what, instead, i + 1);
        }
    }

    fn call(&mut self, i: usize, php: String) {
        let js = api::js_name(&php);
        let line = self.toks[i].line;
        self.out.calls.push(Call { line, php, js });
    }

    fn block(&mut self, i: usize, what: &'static str, instead: &'static str, upto: usize) {
        let line = self.toks[i].line;
        let end = self.pairs.get(&(upto)).copied().unwrap_or(upto);
        let code = self.text(i, end.min(self.toks.len().saturating_sub(1)));
        self.out.blockers.push(Blocker {
            line,
            what,
            code,
            instead,
        });
    }
}
