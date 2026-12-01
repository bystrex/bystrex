//! Page and section property fields ("Section properties"): common properties as separate fields,
//! the rest as `name = value` lines.

use std::collections::BTreeMap;

use bystrex_core::page_dirs;

use crate::params::Params;
use crate::view::Field;

/// A field set: own fields (`property`, field name, label) and names that
/// cannot be properties.
pub(crate) struct PropFields {
    own: &'static [(&'static str, &'static str, &'static str)],
    reserved: &'static [&'static str],
}

const KEYWORDS: (&str, &str, &str) = ("keywords", "KEYWORDS", "Keywords (META KEYWORDS)");
const ROBOTS: (&str, &str, &str) = ("robots", "ROBOTS", "Indexing (META ROBOTS)");

/// Page: `title` and `description` are its own fields.
pub(crate) const PAGE: PropFields = PropFields {
    own: &[KEYWORDS, ROBOTS],
    reserved: &["title", "description"],
};

/// Section: the description is a property too, pages inherit it.
pub(crate) const FOLDER: PropFields = PropFields {
    own: &[
        (
            "description",
            "DESCRIPTION",
            "Description (META DESCRIPTION)",
        ),
        KEYWORDS,
        ROBOTS,
    ],
    reserved: &[],
};

impl PropFields {
    /// Form fields; when shown again after an error, what was entered.
    pub(crate) fn fields(
        &self,
        props: &BTreeMap<String, String>,
        sent: Option<&Params>,
    ) -> Vec<Field> {
        let mut out: Vec<Field> = self
            .own
            .iter()
            .map(|(key, name, label)| {
                let value = match sent {
                    Some(form) => form.text(name),
                    None => props.get(*key).cloned().unwrap_or_default(),
                };
                Field::new("text", *name, *label).value(value)
            })
            .collect();
        let other = match sent {
            Some(form) => form.text("PROPERTIES"),
            None => props
                .iter()
                .filter(|(k, _)| self.own.iter().all(|(own, _, _)| own != k))
                .map(|(k, v)| format!("{k} = {v}\n"))
                .collect(),
        };
        out.push(
            Field::new("textarea", "PROPERTIES", "Other properties")
                .value(other)
                .hint("one \"name = value\" per line; in a template: page_props.name; whatever the page lacks is taken from the section properties"),
        );
        out
    }

    /// Properties from the form; an error is text for the user.
    pub(crate) fn parse(&self, form: &Params) -> Result<BTreeMap<String, String>, String> {
        let mut props = BTreeMap::new();
        for (key, name, _) in self.own {
            let value = form.text(name).trim().to_owned();
            if !value.is_empty() {
                props.insert((*key).to_owned(), value);
            }
        }
        for line in form.text("PROPERTIES").lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("Property \"{line}\": \"name = value\" is required."))?;
            let (key, value) = (key.trim(), value.trim());
            let name = page_dirs::property_name(key)
                .filter(|n| !self.reserved.contains(&n.as_str()))
                .ok_or_else(|| {
                    format!(
                        "Property \"{key}\": the name consists of ASCII letters, digits and _{}.",
                        self.reserved_hint()
                    )
                })?;
            if props.contains_key(&name) {
                return Err(format!("Property \"{name}\" is specified twice."));
            }
            if !value.is_empty() {
                props.insert(name, value.to_owned());
            }
        }
        page_dirs::normalize(props).map_err(|e| format!("Properties: {e}."))
    }

    fn reserved_hint(&self) -> String {
        match self.reserved {
            [] => String::new(),
            names => format!(", except {}", names.join(" and")),
        }
    }
}
