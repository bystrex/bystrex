//! The "Infoblock", "SEO" and "Fields" tabs of the infoblock settings:
//! the `[iblock]` header of the schema file ↔ form fields. Field names follow the previous
//! system (`LIST_PAGE_URL`, `DETAIL_PAGE_URL`, ...).

use bystrex_core::iblock_types::IblockType;
use bystrex_core::schema::{FilterUrls, IblockHeader, IblockKind};
use bystrex_core::sites::SiteConfig;

use super::code_translit;
use crate::params::Params;
use crate::view::{Choice, Field, Grid};

/// Element fields whose required flag is set on the "Fields" tab.
pub(super) const OPTIONAL_FIELDS: &[(&str, &str)] = &[
    ("IBLOCK_SECTION", "Section links"),
    ("ACTIVE_FROM", "Active from"),
    ("ACTIVE_TO", "Active to"),
    ("SORT", "Sort"),
    ("PREVIEW_PICTURE", "Preview picture"),
    ("PREVIEW_TEXT", "Preview text"),
    ("DETAIL_PICTURE", "Detail picture"),
    ("DETAIL_TEXT", "Detail text"),
    ("CODE", "Symbolic code"),
    ("TAGS", "Tags"),
];

/// Fields that are always required.
const ALWAYS: &[&str] = &["Active", "Name", "External code"];

/// A new infoblock of a type: addresses come from the type code, as the previous system suggests.
pub(super) fn new_header(type_id: &str) -> IblockHeader {
    IblockHeader {
        code: String::new(),
        id: None,
        name: String::new(),
        description: None,
        type_id: Some(type_id.to_owned()),
        xml_id: None,
        kind: IblockKind::Content,
        url_list: Some(format!("#SITE_DIR#/{type_id}/")),
        url_section: Some(format!("#SITE_DIR#/{type_id}/#SECTION_CODE_PATH#/")),
        url_element: Some(format!(
            "#SITE_DIR#/{type_id}/#SECTION_CODE_PATH#/#ELEMENT_CODE#/"
        )),
        template_list: None,
        template_element: None,
        page_size: None,
        seo_section_title: None,
        seo_section_description: None,
        seo_element_title: None,
        seo_element_description: None,
        filter_urls: FilterUrls::Short,
        code_unique: false,
        code_translit: None,
        section_code_translit: None,
        rest: false,
        sites: Vec::new(),
        required_fields: Vec::new(),
    }
}

fn opt(form: &Params, key: &str) -> Option<String> {
    Some(form.text(key)).filter(|v| !v.is_empty())
}

/// The header from the form. Fields not in the form (previous ID, view) are taken from `base`.
/// Infoblock sites from the form. Only the default site is the same as no binding:
/// the file does not change. No field (a single site) keeps the previous binding.
fn sites_from(form: &Params, base: &IblockHeader, sites: &[SiteConfig]) -> Vec<String> {
    if sites.len() < 2 {
        return base.sites.clone();
    }
    let picked: Vec<String> = sites
        .iter()
        .filter(|s| form.all("LID[]").contains(&s.id.as_str()))
        .map(|s| s.id.clone())
        .collect();
    let default = sites.get(bystrex_core::sites::default_index(sites));
    match (picked.as_slice(), default) {
        ([only], Some(d)) if *only == d.id => Vec::new(),
        _ => picked,
    }
}

pub(super) fn header_from(
    form: &Params,
    base: &IblockHeader,
    code: String,
    sites: &[SiteConfig],
) -> IblockHeader {
    IblockHeader {
        sites: sites_from(form, base, sites),
        code,
        name: form.text("NAME"),
        description: opt(form, "DESCRIPTION"),
        type_id: opt(form, "IBLOCK_TYPE_ID"),
        xml_id: opt(form, "XML_ID"),
        url_list: opt(form, "LIST_PAGE_URL"),
        url_section: opt(form, "SECTION_PAGE_URL"),
        url_element: opt(form, "DETAIL_PAGE_URL"),
        template_list: opt(form, "TEMPLATE_LIST"),
        template_element: opt(form, "TEMPLATE_ELEMENT"),
        page_size: form
            .int("PAGE_SIZE")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0),
        seo_section_title: opt(form, "SECTION_META_TITLE"),
        seo_section_description: opt(form, "SECTION_META_DESCRIPTION"),
        seo_element_title: opt(form, "ELEMENT_META_TITLE"),
        seo_element_description: opt(form, "ELEMENT_META_DESCRIPTION"),
        filter_urls: if form.get("FILTER_URLS") == Some("bitrix") {
            FilterUrls::Bitrix
        } else {
            FilterUrls::Short
        },
        code_unique: form.flag("CODE_UNIQUE"),
        code_translit: code_translit::from_form(form, ""),
        section_code_translit: code_translit::from_form(form, "SECTION_"),
        rest: form.flag("REST_ON"),
        required_fields: OPTIONAL_FIELDS
            .iter()
            .filter(|(code, _)| form.flag(&format!("REQ_{code}")))
            .map(|(code, _)| (*code).to_owned())
            .collect(),
        ..base.clone()
    }
}

fn text(name: &str, label: &str, value: &Option<String>) -> Field {
    Field::new("text", name, label).value(value.clone().unwrap_or_default())
}

/// The "Infoblock" tab.
pub(super) fn main_tab(
    h: &IblockHeader,
    db_id: Option<i64>,
    existing: bool,
    types: &[IblockType],
    sites: &[SiteConfig],
) -> Vec<Field> {
    let mut out = Vec::new();
    if let Some(id) = db_id {
        out.push(Field::readonly("ID", id.to_string()));
    }
    out.push(if existing {
        Field::readonly("Symbolic code", &h.code)
    } else {
        Field::new("text", "CODE", "Symbolic code")
            .value(&h.code)
            .required(true)
            .hint("Latin letters, digits and _; this is the schema/<code>.toml file name")
    });
    out.extend([
        Field::new("select", "IBLOCK_TYPE_ID", "Information block type")
            .options(
                types
                    .iter()
                    .map(|t| Choice::new(&t.id, format!("[{}] {}", t.id, t.name)))
                    .collect(),
            )
            .value(h.type_id.clone().unwrap_or_default()),
        Field::new("text", "NAME", "Name")
            .value(&h.name)
            .required(true),
        text("XML_ID", "External code", &h.xml_id),
    ]);
    if sites.len() > 1 {
        let picked = if h.sites.is_empty() {
            let default = sites.get(bystrex_core::sites::default_index(sites));
            default.map(|s| vec![s.id.clone()]).unwrap_or_default()
        } else {
            h.sites.clone()
        };
        out.push(
            Field::new("multiselect", "LID[]", "Site links")
                .options(
                    sites
                        .iter()
                        .map(|s| Choice::new(&s.id, format!("[{}] {}", s.id, s.name)))
                        .collect(),
                )
                .values(picked)
                .hint("the first site gives #SITE_DIR# in page addresses"),
        );
    }
    out.extend([
        Field::new("checkbox", "REST_ON", "REST access enabled")
            .checked(h.rest)
            .hint("elements are available in /api/ by group permissions on the infoblock"),
        Field::new("textarea", "DESCRIPTION", "Description")
            .value(h.description.clone().unwrap_or_default()),
        Field::heading("Page addresses"),
        text("LIST_PAGE_URL", "Information block page URL", &h.url_list)
            .hint("#SITE_DIR#, #IBLOCK_CODE#, #IBLOCK_TYPE_ID#"),
        text("SECTION_PAGE_URL", "Section page URL", &h.url_section)
            .hint("#SECTION_ID#, #SECTION_CODE#, #SECTION_CODE_PATH#"),
        text("DETAIL_PAGE_URL", "Detail page URL", &h.url_element)
            .hint("#ELEMENT_ID#, #ELEMENT_CODE#, #SECTION_CODE_PATH#"),
        Field::new("number", "PAGE_SIZE", "Elements per page")
            .value(h.page_size.map(|n| n.to_string()).unwrap_or_default())
            .hint("20 by default"),
        Field::new("select", "FILTER_URLS", "Smart filter addresses")
            .options(vec![
                Choice::new("short", "short: /catalog/f/brand-nike/"),
                Choice::new("bitrix", "legacy: /catalog/filter/brand-is-nike/apply/"),
            ])
            .value(match h.filter_urls {
                FilterUrls::Short => "short",
                FilterUrls::Bitrix => "bitrix",
            }),
        Field::heading("Site templates"),
        text(
            "TEMPLATE_LIST",
            "List and section template",
            &h.template_list,
        )
        .hint("<code>.html by default"),
        text("TEMPLATE_ELEMENT", "Element template", &h.template_element)
            .hint("<code>.element.html by default"),
    ]);
    out
}

/// The "SEO" tab.
pub(super) fn seo_tab(h: &IblockHeader) -> Vec<Field> {
    let hint = "for example {=this.Name} — {=parent.Name}";
    vec![
        Field::heading("For sections"),
        text(
            "SECTION_META_TITLE",
            "META TITLE template",
            &h.seo_section_title,
        )
        .hint(hint),
        text(
            "SECTION_META_DESCRIPTION",
            "META DESCRIPTION template",
            &h.seo_section_description,
        ),
        Field::heading("For elements"),
        text(
            "ELEMENT_META_TITLE",
            "META TITLE template",
            &h.seo_element_title,
        )
        .hint(hint),
        text(
            "ELEMENT_META_DESCRIPTION",
            "META DESCRIPTION template",
            &h.seo_element_description,
        ),
    ]
}

/// The "Fields" tab: a field and whether it is required.
pub(super) fn fields_tab(h: &IblockHeader) -> Vec<Field> {
    let mut rows: Vec<Vec<Field>> = ALWAYS
        .iter()
        .map(|name| vec![Field::readonly("", *name), Field::readonly("", "always")])
        .collect();
    rows.extend(OPTIONAL_FIELDS.iter().map(|(code, name)| {
        vec![
            Field::readonly("", *name),
            Field::new("checkbox", format!("REQ_{code}"), "")
                .checked(h.required_fields.iter().any(|f| f == code)),
        ]
    }));
    let mut fields = vec![
        Field::grid(
            "Element fields",
            Grid {
                columns: vec!["Field".into(), "Req.".into()],
                rows,
            },
        ),
        Field::heading("Symbolic code"),
        Field::new(
            "checkbox",
            "CODE_UNIQUE",
            "If the code is set, check it for uniqueness",
        )
        .checked(h.code_unique),
    ];
    fields.extend(code_translit::fields(
        "",
        "element",
        h.code_translit.as_ref(),
    ));
    fields.push(Field::heading("Section symbolic code"));
    fields.extend(code_translit::fields(
        "SECTION_",
        "section",
        h.section_code_translit.as_ref(),
    ));
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(id: &str, default: bool) -> SiteConfig {
        SiteConfig {
            id: id.into(),
            is_default: default,
            ..SiteConfig::default()
        }
    }

    #[test]
    fn sites_of_iblock() {
        let base = new_header("news");
        let one = [site("s1", true)];
        let two = [site("s1", true), site("en", false)];
        let form = Params::parse("LID%5B%5D=en&LID%5B%5D=s1");
        // One site: no field in the form, the previous binding stays.
        assert!(sites_from(&form, &base, &one).is_empty());
        assert_eq!(sites_from(&form, &base, &two), ["s1", "en"]);
        // Only the default site is the same as no binding: the file does not change.
        assert!(sites_from(&Params::parse("LID%5B%5D=s1"), &base, &two).is_empty());
        assert_eq!(
            sites_from(&Params::parse("LID%5B%5D=en"), &base, &two),
            ["en"]
        );
    }
}
