//! Address templates (SEF masks) in the publicly documented 1C-Bitrix format:
//! `#SITE_DIR#/news/#SECTION_CODE_PATH#/#ELEMENT_CODE#/`.
//!
//! The address is built the same way as in Bitrix: codes are percent-encoded
//! (RFC 3986, leaving only Latin letters, digits and `- _ . ~` unencoded), `#SITE_DIR#`,
//! `#SERVER_NAME#` and the template text stay as is, repeated `/` are collapsed
//! everywhere except `//` after `:`, an unknown macro stays text.
//! The expected addresses are the `url_template` cases in `fixtures/compat/seo-cases.json`.

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

/// Everything except Latin letters, digits and `- _ . ~`.
const CODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// What the mask belongs to: this determines the meaning of `#ID#`, `#CODE#` and `#EXTERNAL_ID#`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskKind {
    List,
    Section,
    Element,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Macro {
    SiteDir,
    ServerName,
    Lang,
    IblockTypeId,
    IblockId,
    IblockCode,
    IblockExternalId,
    Id,
    Code,
    ExternalId,
    ElementId,
    ElementCode,
    SectionId,
    SectionCode,
    SectionCodePath,
    ProductUrl,
}

const MACROS: &[(&str, Macro)] = &[
    ("SITE_DIR", Macro::SiteDir),
    ("SERVER_NAME", Macro::ServerName),
    ("LANG", Macro::Lang),
    ("IBLOCK_TYPE_ID", Macro::IblockTypeId),
    ("IBLOCK_ID", Macro::IblockId),
    ("IBLOCK_CODE", Macro::IblockCode),
    ("IBLOCK_EXTERNAL_ID", Macro::IblockExternalId),
    ("ID", Macro::Id),
    ("CODE", Macro::Code),
    ("EXTERNAL_ID", Macro::ExternalId),
    ("ELEMENT_ID", Macro::ElementId),
    ("ELEMENT_CODE", Macro::ElementCode),
    ("SECTION_ID", Macro::SectionId),
    ("SECTION_CODE", Macro::SectionCode),
    ("SECTION_CODE_PATH", Macro::SectionCodePath),
    ("PRODUCT_URL", Macro::ProductUrl),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Macro(Macro),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlMask {
    kind: MaskKind,
    parts: Vec<Part>,
    problems: Vec<String>,
}

/// Macro values. An empty value and an ID equal to 0 are substituted as an empty string.
#[derive(Debug, Clone, Copy, Default)]
pub struct MaskVars<'a> {
    pub site_dir: &'a str,
    pub server_name: &'a str,
    pub lang: &'a str,
    pub iblock_type_id: &'a str,
    pub iblock_id: Option<i64>,
    pub iblock_code: &'a str,
    pub iblock_external_id: &'a str,
    pub section_id: Option<i64>,
    pub section_code: &'a str,
    /// Section codes from the root to the section (for an element, to the main section).
    pub section_path: &'a [&'a str],
    pub element_id: Option<i64>,
    pub element_code: &'a str,
    /// External code of the entity itself: the section in a section mask, the element in an element mask.
    pub external_id: &'a str,
    /// Address of the parent product of an offer.
    pub product_url: &'a str,
}

impl UrlMask {
    /// Parsing never fails; findings go to [`Self::problems`].
    pub fn parse(mask: &str, kind: MaskKind) -> Self {
        let mut parts = Vec::new();
        let mut problems = Vec::new();
        let mut text = String::new();
        let mut rest = mask;
        while let Some(c) = rest.chars().next() {
            let found = rest.strip_prefix('#').and_then(|after| {
                MACROS.iter().find_map(|(name, m)| {
                    let tail = after.strip_prefix(name)?.strip_prefix('#')?;
                    Some((*name, *m, tail))
                })
            });
            if let Some((name, m, tail)) = found {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                if !allowed(m, kind) {
                    problems.push(format!("macro #{name}# is always empty in this mask"));
                }
                parts.push(Part::Macro(m));
                rest = tail;
                continue;
            }
            if c == '#' {
                if let Some(name) = unknown_macro(&rest[1..]) {
                    problems.push(format!("unknown macro #{name}# will stay in the address"));
                }
            }
            text.push(c);
            rest = &rest[c.len_utf8()..];
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        if mask.trim().is_empty() {
            problems.push("the mask is empty".to_owned());
        }
        Self {
            kind,
            parts,
            problems,
        }
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// The address as the previous system output it: percent-encoded.
    pub fn render(&self, vars: &MaskVars<'_>) -> String {
        let mut raw = String::new();
        for part in &self.parts {
            match part {
                Part::Text(t) => raw.push_str(t),
                Part::Macro(m) => self.push_macro(&mut raw, *m, vars),
            }
        }
        collapse_slashes(&raw)
    }

    /// Path for routing and storage: the decoded [`Self::render`].
    pub fn render_path(&self, vars: &MaskVars<'_>) -> String {
        decode_path(&self.render(vars))
    }

    fn push_macro(&self, out: &mut String, m: Macro, v: &MaskVars<'_>) {
        let section = self.kind == MaskKind::Section;
        let code = |out: &mut String, s: &str| out.extend(utf8_percent_encode(s, CODE_SET));
        let id = |out: &mut String, id: Option<i64>| {
            if let Some(id) = id.filter(|id| *id != 0) {
                out.push_str(&id.to_string());
            }
        };
        match m {
            Macro::SiteDir => out.push_str(v.site_dir),
            Macro::ServerName => out.push_str(v.server_name),
            Macro::Lang => out.push_str(v.lang),
            Macro::ProductUrl => out.push_str(v.product_url),
            Macro::IblockTypeId => code(out, v.iblock_type_id),
            Macro::IblockId => id(out, v.iblock_id),
            Macro::IblockCode => code(out, v.iblock_code),
            Macro::IblockExternalId => code(out, v.iblock_external_id),
            Macro::ExternalId => code(out, v.external_id),
            Macro::Id if section => id(out, v.section_id),
            Macro::Code if section => code(out, v.section_code),
            Macro::Id | Macro::ElementId => id(out, v.element_id),
            Macro::Code | Macro::ElementCode => code(out, v.element_code),
            Macro::SectionId => id(out, v.section_id),
            Macro::SectionCode => code(out, v.section_code),
            Macro::SectionCodePath => {
                for (i, segment) in v.section_path.iter().enumerate() {
                    if i > 0 {
                        out.push('/');
                    }
                    code(out, segment);
                }
            }
        }
    }
}

fn allowed(m: Macro, kind: MaskKind) -> bool {
    let entity = matches!(
        m,
        Macro::Id | Macro::Code | Macro::ExternalId | Macro::ProductUrl
    );
    let section = matches!(
        m,
        Macro::SectionId | Macro::SectionCode | Macro::SectionCodePath
    );
    let element = matches!(m, Macro::ElementId | Macro::ElementCode);
    match kind {
        MaskKind::List => !(entity || section || element),
        MaskKind::Section => !(element || m == Macro::ProductUrl),
        MaskKind::Element => true,
    }
}

/// `FOO` for `FOO#…`: a name of uppercase Latin letters, digits and `_`.
fn unknown_macro(after_hash: &str) -> Option<&str> {
    let end = after_hash.find('#')?;
    let name = &after_hash[..end];
    let looks_like = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    looks_like.then_some(name)
}

/// A run of `/` becomes one `/`; after `:`, exactly `//` (`http:///x` → `http://x`).
/// An address without a scheme gets a leading `/`.
fn collapse_slashes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 1);
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '/' {
            out.push(c);
            continue;
        }
        while chars.peek() == Some(&'/') {
            chars.next();
        }
        out.push_str(if out.ends_with(':') { "//" } else { "/" });
    }
    if !out.starts_with('/') && !has_scheme(&out) {
        out.insert(0, '/');
    }
    out
}

fn has_scheme(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    })
}

/// Decodes `%D0%BD…` into UTF-8. Paths in the database and in lookups are decoded.
pub fn decode_path(raw: &str) -> String {
    percent_encoding::percent_decode_str(raw.trim())
        .decode_utf8_lossy()
        .into_owned()
}

/// An address inside this site: `/path`, but not `//host` and not `/\host`, since the browser
/// reads both as an address of another site.
pub fn local_path(url: &str) -> bool {
    url.starts_with('/')
        && !url[1..].starts_with(['/', '\\'])
        && !url.contains('\\')
        && !url.chars().any(char::is_control)
}

/// Page path for a redirect to the same page: leading `/` and `\` are reduced to
/// one `/`.
pub fn same_site_path(path: &str) -> String {
    format!("/{}", path.trim_start_matches(['/', '\\']))
}

#[cfg(test)]
mod tests;
