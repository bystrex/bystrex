//! Infoblock schema: what `schema/*.toml` describes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::seo::SeoTemplate;
use crate::urlmask::{MaskKind, UrlMask};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IblockKind {
    #[default]
    Content,
    Catalog,
}

/// Smart filter address format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FilterUrls {
    /// `/catalog/f/brand-nike,puma/price-100..500/`.
    #[default]
    Short,
    /// As in Bitrix: `/catalog/filter/brand-is-nike-or-puma/price-from-100-to-500/apply/`.
    /// Site addresses do not change after migration.
    Bitrix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PropertyType {
    #[default]
    String,
    Text,
    Html,
    Number,
    Bool,
    Date,
    Enum,
    File,
    Element,
    Section,
    Reference,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PropertySchema {
    pub code: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyType,
    #[serde(default, skip_serializing_if = "is_false")]
    pub multiple: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub filterable: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sortable: bool,
    /// Reference book code for `type = "reference"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Allowed values for `type = "enum"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    /// External codes of list values (value → code): previous filter addresses
    /// are parsed by them. Filled by the import.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub value_xml_ids: BTreeMap<String, String>,
    /// Numeric IDs of list options (value → ID) on the previous site: the
    /// `PROPERTY_<CODE>` filter in the list API accepts an option ID. The order of `values`
    /// is the options' sort order. Filled by the import.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub value_ids: BTreeMap<String, i64>,
    /// Numeric property identifier on the previous site: previous filter addresses
    /// may have referred to the property by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_id: Option<i64>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Infoblock header: the `[iblock]` table.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IblockHeader {
    pub code: String,
    /// Infoblock ID in the previous system; stored in the database as is (`#IBLOCK_ID#`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub name: String,
    /// Infoblock description: the `iblock.previewtext` and `iblock.detailtext` fields of SEO templates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The previous system's infoblock type: the `#IBLOCK_TYPE_ID#` macro in masks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<String>,
    /// Infoblock external code: the `#IBLOCK_EXTERNAL_ID#` macro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml_id: Option<String>,
    #[serde(default)]
    pub kind: IblockKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_list: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_element: Option<String>,
    /// List and section template; `<code>.html` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_list: Option<String>,
    /// Element template; `<code>.element.html` by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_element: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seo_section_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seo_section_description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seo_element_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seo_element_description: Option<String>,
    /// Smart filter address format; short by default.
    #[serde(default, skip_serializing_if = "is_default")]
    pub filter_urls: FilterUrls,
    /// The element's symbolic code is unique within the infoblock (case-insensitive).
    #[serde(default, skip_serializing_if = "is_default")]
    pub code_unique: bool,
    /// "Transliterate from the name when adding an element" and its settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_translit: Option<crate::translit::CodeSettings>,
    /// The same for the section's symbolic code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_code_translit: Option<crate::translit::CodeSettings>,
    /// "REST access enabled": the infoblock is available in `/api/` by group permissions.
    #[serde(default, skip_serializing_if = "is_default")]
    pub rest: bool,
    /// Infoblock sites (`LID`); the first gives `#SITE_DIR#`. Empty means the default site.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<String>,
    /// Required element fields: `PREVIEW_TEXT`, `DETAIL_TEXT`, `CODE`, `XML_ID`, ...
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_fields: Vec<String>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A filter landing page: its own title, `h1` and description for the selection.
/// The `[[landing]]` table in the manual schema file.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Landing {
    /// Canonical filter address: `/vacancies/f/city-moskva/`.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// SEO text (HTML) for the template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `false` means the page is closed from indexing (`noindex`).
    #[serde(default = "yes")]
    pub index: bool,
}

fn yes() -> bool {
    true
}

/// The whole infoblock: header and properties from the manual and `.auto.toml` files.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IblockSchema {
    #[serde(flatten)]
    pub header: IblockHeader,
    pub properties: Vec<PropertySchema>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub landings: Vec<Landing>,
    /// The file the header was taken from (relative to the project root).
    #[serde(skip)]
    pub file: String,
}

pub const DEFAULT_PAGE_SIZE: u32 = 20;

impl IblockSchema {
    pub fn code(&self) -> &str {
        &self.header.code
    }

    pub fn template_list(&self) -> String {
        self.header
            .template_list
            .clone()
            .unwrap_or_else(|| format!("{}.html", self.header.code))
    }

    pub fn template_element(&self) -> String {
        self.header
            .template_element
            .clone()
            .unwrap_or_else(|| format!("{}.element.html", self.header.code))
    }

    pub fn page_size(&self) -> u32 {
        self.header.page_size.unwrap_or(DEFAULT_PAGE_SIZE).max(1)
    }

    pub fn property(&self, code: &str) -> Option<&PropertySchema> {
        self.properties.iter().find(|p| p.code == code)
    }

    pub fn list_mask(&self) -> Option<UrlMask> {
        parse_mask(self.header.url_list.as_deref(), MaskKind::List)
    }

    pub fn section_mask(&self) -> Option<UrlMask> {
        parse_mask(self.header.url_section.as_deref(), MaskKind::Section)
    }

    pub fn element_mask(&self) -> Option<UrlMask> {
        parse_mask(self.header.url_element.as_deref(), MaskKind::Element)
    }

    /// Masks and SEO templates the previous system silently handled
    /// (an empty string, a macro stays text). The site works, `bystrex check` warns.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let codes: Vec<&str> = self.properties.iter().map(|p| p.code.as_str()).collect();
        let masks = [
            ("url_list", &self.header.url_list, MaskKind::List),
            ("url_section", &self.header.url_section, MaskKind::Section),
            ("url_element", &self.header.url_element, MaskKind::Element),
        ];
        for (field, mask, kind) in masks {
            if let Some(mask) = mask {
                let problems = UrlMask::parse(mask, kind).problems().to_vec();
                out.extend(problems.into_iter().map(|p| format!("{field}: {p}")));
            }
        }
        let seo = [
            ("seo_section_title", &self.header.seo_section_title),
            (
                "seo_section_description",
                &self.header.seo_section_description,
            ),
            ("seo_element_title", &self.header.seo_element_title),
            (
                "seo_element_description",
                &self.header.seo_element_description,
            ),
        ];
        for (field, template) in seo {
            if let Some(template) = template {
                let t = SeoTemplate::parse(template);
                out.extend(t.problems().iter().map(|p| format!("{field}: {p}")));
                for code in t.property_codes() {
                    if !codes.iter().any(|c| c.eq_ignore_ascii_case(&code)) {
                        out.push(format!("{field}: the infoblock has no property \"{code}\""));
                    }
                }
            }
        }
        out
    }

    /// Semantic schema errors. `references` are the codes of known reference books.
    pub fn problems(&self, references: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        if self.header.id.is_some_and(|id| id <= 0) {
            out.push("the infoblock id must be positive".to_owned());
        }
        if !is_code(&self.header.code) {
            out.push(format!(
                "infoblock code \"{}\": Latin letters, digits and _ are allowed",
                self.header.code
            ));
        }
        let codes: Vec<&str> = self.properties.iter().map(|p| p.code.as_str()).collect();
        for (i, p) in self.properties.iter().enumerate() {
            if !is_code(&p.code) {
                out.push(format!(
                    "property \"{}\": Latin letters, digits and _ are allowed",
                    p.code
                ));
            }
            if codes[..i].contains(&p.code.as_str()) {
                out.push(format!("property \"{}\" is declared twice", p.code));
            }
            if p.filterable && crate::filter::facet_kind(p).is_none() {
                out.push(format!(
                    "property \"{}\": no filter is built for type {:?}; filterable = true \
                     is allowed for string, enum, bool, number, reference, element, section",
                    p.code, p.kind
                ));
            }
            if let Some(value) = p.value_xml_ids.keys().find(|v| !p.values.contains(v)) {
                out.push(format!(
                    "property \"{}\": value_xml_ids has the value \"{value}\" that is not in values",
                    p.code
                ));
            }
            match (p.kind, &p.reference) {
                (PropertyType::Reference, None) => out.push(format!(
                    "property \"{}\": type = \"reference\" requires the reference key",
                    p.code
                )),
                (PropertyType::Reference, Some(r)) if !references.contains(r) => out.push(format!(
                    "property \"{}\": reference book \"{r}\" is not in schema/",
                    p.code
                )),
                (kind, Some(_)) if kind != PropertyType::Reference => out.push(format!(
                    "property \"{}\": the reference key is allowed only for type = \"reference\"",
                    p.code
                )),
                _ => {}
            }
        }
        for landing in &self.landings {
            if let Err(e) = self.check_landing(landing) {
                out.push(format!("landing {}: {e}", landing.url));
            }
        }
        out
    }

    /// A landing page must point to a canonical filter address of this infoblock.
    fn check_landing(&self, landing: &Landing) -> Result<(), String> {
        use crate::filter::{split_path, FilterSpec};
        if self.header.filter_urls == FilterUrls::Bitrix {
            // String values are known only from the index: only the address shape is checked.
            return split_path(&landing.url)
                .filter(|p| p.legacy)
                .map(|_| ())
                .ok_or_else(|| {
                    "expected an address like /<list>/filter/<code>-is-<value>/apply/".into()
                });
        }
        let path = split_path(&landing.url)
            .filter(|p| !p.legacy)
            .ok_or("expected an address like /<list>/f/<code>-<value>/")?;
        let spec = FilterSpec::parse_canonical(path.segments, self)?;
        let canonical = spec.url(path.base, self, |_| Vec::new());
        if canonical != landing.url {
            return Err(format!(
                "the address is not canonical, expected {canonical}"
            ));
        }
        Ok(())
    }

    /// The landing page for a canonical filter address.
    pub fn landing(&self, url: &str) -> Option<&Landing> {
        self.landings.iter().find(|l| l.url == url)
    }

    /// Whether the infoblock has properties for the smart filter.
    pub fn has_filter(&self) -> bool {
        self.properties
            .iter()
            .any(|p| p.filterable && crate::filter::facet_kind(p).is_some())
    }
}

fn parse_mask(mask: Option<&str>, kind: MaskKind) -> Option<UrlMask> {
    mask.map(|m| UrlMask::parse(m, kind))
}

/// Symbolic code: Latin letters, digits, underscore; not starting with a digit.
pub fn is_code(code: &str) -> bool {
    let mut chars = code.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reference book (the counterpart of a Highload block): the `[reference]` table.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceSchema {
    pub code: String,
    pub name: String,
    /// Record fields other than the name, external code and sort: `[[property]]`
    /// of the same file (like `UF_*` of a Highload block).
    #[serde(skip)]
    pub properties: Vec<PropertySchema>,
}
