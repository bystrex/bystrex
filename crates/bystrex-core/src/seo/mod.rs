//! SEO templates in the previous system's publicly documented format:
//! `{=this.Name}`, `{=lower this.Name}`, `{=concat this.Name parent.Name " / "}`,
//! the `/l` and `/t-` modifiers at the end of the template.
//!
//! Parsing is lenient, as before: an unknown function or field, a space
//! after `{=`, an unclosed bracket do not break the page but give an empty value.
//! All of this is collected in [`SeoTemplate::problems`], and `bystrex check`
//! warns about it. The expected behavior is the `seo_template` cases in
//! `fixtures/compat/seo-cases.json`.

mod eval;
mod parse;

use serde_json::{Map, Value};

use crate::translit::{translit, Translit};
use parse::{Arg, FieldRef, Formula, Modifier, Node, Parser};

#[derive(Debug, Clone, PartialEq)]
pub struct SeoTemplate {
    nodes: Vec<Node>,
    modifiers: Vec<Modifier>,
    problems: Vec<String>,
}

/// Fields of one entity: element, section or infoblock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SeoEntity<'a> {
    pub name: &'a str,
    pub code: &'a str,
    pub preview_text: &'a str,
    pub detail_text: &'a str,
}

/// Data of the page the meta tag is built for.
#[derive(Debug, Clone, Default)]
pub struct SeoData<'a> {
    pub this: SeoEntity<'a>,
    /// For an element, the main section; for a section, the parent
    /// (for a root section, the infoblock).
    pub parent: Option<SeoEntity<'a>>,
    pub iblock: SeoEntity<'a>,
    /// Section names from the root: `this.sections.name`.
    pub sections: Vec<&'a str>,
    pub props: Option<&'a Map<String, Value>>,
}

impl SeoTemplate {
    /// Parsing never fails; findings go to [`Self::problems`].
    pub fn parse(source: &str) -> Self {
        let (body, modifiers) = parse::split_modifiers(source);
        let mut parser = Parser::new(body);
        let nodes = parser.nodes();
        Self {
            nodes,
            modifiers,
            problems: parser.problems,
        }
    }

    /// Constructs the previous system silently turned into an empty string.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Property codes the template refers to.
    pub fn property_codes(&self) -> Vec<String> {
        fn walk(f: &Formula, out: &mut Vec<String>) {
            match f {
                Formula::Field(FieldRef::Property(code)) => out.push(code.clone()),
                Formula::Call(_, args) => {
                    for arg in args {
                        match arg {
                            Arg::Formula(f) => walk(f, out),
                            Arg::Field(FieldRef::Property(code)) => out.push(code.clone()),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for node in &self.nodes {
            if let Node::Formula(f) = node {
                walk(f, &mut out);
            }
        }
        out
    }

    /// Text as is: no trimming of spaces and no HTML escaping.
    /// A failed evaluation (for example, `limit` with a non-numeric limit)
    /// gives an empty string as a whole.
    pub fn render(&self, data: &SeoData<'_>) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            match node {
                Node::Text(t) => out.push_str(t),
                Node::Formula(f) => match eval::formula(f, data) {
                    Some(values) => out.push_str(&values.join(" ")),
                    None => return String::new(),
                },
            }
        }
        for m in &self.modifiers {
            out = match m {
                Modifier::Lower => out.to_lowercase(),
                Modifier::Translit(c) => {
                    let repl = c.map(String::from).unwrap_or_default();
                    translit(&out, &Translit::seo(&repl))
                }
            };
        }
        out
    }
}

#[cfg(test)]
mod compat_tests;
#[cfg(test)]
mod tests;
