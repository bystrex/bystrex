//! The element form: built from the infoblock schema. Tabs
//! "Element", "Preview", "Detail", "SEO" (own meta tags and tags), "Sections";
//! properties are on the "Element" tab.
//! Saving is a write with Bitrix validations and events; errors appear above the tabs,
//! and the input is kept.

use axum::response::Response;
use bystrex_core::schema::PropertyType;
use bystrex_web::clean_html::HtmlTrust;
use serde_json::{json, Map, Value};

use super::element_props::prop_field;
use super::element_site;
use super::element_values::{from_db, from_form, Values};
use super::iblock::{self, IblockCtx};
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::view::{split_errors, Choice, Field, FormView, Link, Tab};

/// File address: on this site (`/upload/…`) or external over http(s).
fn is_file_url(value: &str) -> bool {
    (value.starts_with('/') && !value.starts_with("//"))
        || value.starts_with("https://")
        || value.starts_with("http://")
}

/// Recent media library files to pick from in a "file" property.
async fn media_choices(page: &Page<'_>) -> Result<Vec<Choice>, AdminError> {
    let items =
        bystrex_db::media::list(page.db, &bystrex_db::media::Query::default(), 500, 0).await?;
    Ok(items
        .into_iter()
        .map(|i| Choice::new(i.url(), i.name))
        .collect())
}

fn required(ib: &IblockCtx<'_>, field: &str) -> bool {
    ib.schema
        .is_some_and(|s| s.header.required_fields.iter().any(|f| f == field))
}

async fn view(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    id: Option<i64>,
    v: &Values,
    errors: Vec<String>,
) -> Result<FormView, AdminError> {
    let mut main = Vec::new();
    if let Some(id) = id {
        main.push(Field::readonly("ID", id.to_string()));
        main.push(Field::readonly("Created", v.text("DATE_CREATE")));
        main.push(Field::readonly("Modified", v.text("TIMESTAMP_X")));
    }
    // A new element is active; a copy is as the original.
    let active = match v.fields.get("ACTIVE") {
        Some(_) => v.text("ACTIVE") == "Y",
        None => id.is_none() && !page.req.is_post(),
    };
    main.extend([
        Field::new("checkbox", "ACTIVE", "Active").checked(active),
        Field::new("text", "ACTIVE_FROM", "Active from")
            .value(v.text("ACTIVE_FROM"))
            .required(required(ib, "ACTIVE_FROM"))
            .hint("DD.MM.YYYY HH:MI:SS"),
        Field::new("text", "ACTIVE_TO", "Active to")
            .value(v.text("ACTIVE_TO"))
            .required(required(ib, "ACTIVE_TO"))
            .hint("DD.MM.YYYY HH:MI:SS"),
        Field::new("text", "NAME", "Name")
            .value(v.text("NAME"))
            .required(true),
        {
            let code = Field::new("text", "CODE", "Symbolic code")
                .value(v.text("CODE"))
                .required(required(ib, "CODE"));
            let translit = ib.schema.is_some_and(|s| s.header.code_translit.is_some());
            if translit && id.is_none() {
                code.hint("empty means from the name")
            } else {
                code
            }
        },
        Field::new("text", "XML_ID", "External code")
            .value(v.text("XML_ID"))
            .required(id.is_some()),
        Field::new("number", "SORT", "Sort").value({
            let sort = v.text("SORT");
            if sort.is_empty() {
                "500".into()
            } else {
                sort
            }
        }),
    ]);
    let props = ib
        .schema
        .map(|s| s.properties.as_slice())
        .unwrap_or_default();
    if !props.is_empty() {
        main.push(Field::heading("Property values"));
        // "File" properties pick an address from the media library.
        let files = if props.iter().any(|p| p.kind == PropertyType::File) {
            media_choices(page).await?
        } else {
            Vec::new()
        };
        main.extend(props.iter().map(|p| prop_field(p, v.prop(&p.code), &files)));
    }
    let mut sections = vec![Choice::new("0", "Top level")];
    sections.extend(iblock::section_choices(page, ib.id).await?);
    let chosen = if v.sections.is_empty() {
        vec!["0".to_owned()]
    } else {
        v.sections.clone()
    };
    let mut tabs = vec![
        Tab::new("edit1", "Element", main),
        Tab::new(
            "edit5",
            "Preview",
            vec![Field::new("textarea", "PREVIEW_TEXT", "Preview text")
                .value(v.text("PREVIEW_TEXT"))
                .required(required(ib, "PREVIEW_TEXT"))],
        ),
        Tab::new(
            "edit6",
            "Details",
            vec![Field::new("textarea", "DETAIL_TEXT", "Detail text")
                .value(v.text("DETAIL_TEXT"))
                .required(required(ib, "DETAIL_TEXT"))],
        ),
        Tab::new(
            "edit14",
            "SEO",
            vec![
                Field::heading("For this element"),
                Field::new(
                    "text",
                    "IPROPERTY_TEMPLATES[ELEMENT_META_TITLE]",
                    "Browser window title (META TITLE)",
                )
                .value(v.seo("ELEMENT_META_TITLE"))
                .hint("empty means from the infoblock SEO template"),
                Field::new(
                    "text",
                    "IPROPERTY_TEMPLATES[ELEMENT_META_KEYWORDS]",
                    "Keywords (META KEYWORDS)",
                )
                .value(v.seo("ELEMENT_META_KEYWORDS")),
                Field::new(
                    "textarea",
                    "IPROPERTY_TEMPLATES[ELEMENT_META_DESCRIPTION]",
                    "Description (META DESCRIPTION)",
                )
                .value(v.seo("ELEMENT_META_DESCRIPTION")),
                Field::new(
                    "text",
                    "IPROPERTY_TEMPLATES[ELEMENT_PAGE_TITLE]",
                    "Element heading",
                )
                .value(v.seo("ELEMENT_PAGE_TITLE")),
                Field::heading("Additional"),
                Field::new("text", "TAGS", "Tags")
                    .value(v.text("TAGS"))
                    .required(required(ib, "TAGS"))
                    .hint("comma-separated"),
            ],
        ),
        Tab::new(
            "edit2",
            "Sections",
            vec![Field::new("multiselect", "IBLOCK_SECTION[]", "Sections")
                .options(sections)
                .values(chosen)
                .required(required(ib, "IBLOCK_SECTION"))],
        ),
    ];
    if super::element_catalog::applies(page, ib.id).await? {
        tabs.push(super::element_catalog::tab(page, id).await?);
    }
    let mut links = vec![Link::new("Element list", ib.list_url())];
    if let Some(id) = id.filter(|_| ib.can_write()) {
        links.push(Link::new("Copy", copy_url(ib, id)));
    }
    if let Some(url) = id
        .map(|_| v.text("DETAIL_PAGE_URL"))
        .filter(|u| !u.is_empty())
    {
        links.push(Link::new("View on site", url));
    }
    Ok(FormView {
        title: match id {
            Some(_) => format!("{}: element \"{}\": editing", ib.name, v.text("NAME")),
            None => format!("{}: adding an element", ib.name),
        },
        tabs,
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".to_owned()),
        links,
        back_url: element_site::back(page).unwrap_or_else(|| ib.list_url()),
        save_and_add: true,
        active_tab: page
            .req
            .form
            .get("active_tab")
            .or(page.req.query.get("tab"))
            .unwrap_or("edit1")
            .to_owned(),
        hidden: Vec::new(),
        multipart: false,
        readonly: false,
    })
}

/// Record fields from the form. Properties the form does not edit (files) are passed
/// as they were: `PROPERTY_VALUES` replaces the element's properties entirely.
fn fields(ib: &IblockCtx<'_>, form: &Params, current: Option<&Values>) -> Map<String, Value> {
    let v = from_form(form);
    let mut f = v.fields.clone();
    if current.is_none() {
        f.insert("IBLOCK_ID".into(), json!(ib.id));
        // "Transliterate from the name when adding": an empty code comes from the name.
        let translit = ib.schema.and_then(|s| s.header.code_translit.as_ref());
        if let Some(settings) = translit.filter(|_| v.text("CODE").trim().is_empty()) {
            f.insert("CODE".into(), json!(settings.code(&v.text("NAME"))));
        }
    }
    let sections: Vec<i64> = v
        .sections
        .iter()
        .filter_map(|s| s.parse().ok())
        .filter(|s| *s > 0)
        .collect();
    f.insert("IBLOCK_SECTION".into(), json!(sections));
    let mut props = Map::new();
    for p in ib
        .schema
        .map(|s| s.properties.as_slice())
        .unwrap_or_default()
    {
        let mut values = v.prop(&p.code);
        if p.kind == PropertyType::File {
            values.retain(|f| is_file_url(f));
        }
        props.insert(
            p.code.clone(),
            if p.multiple {
                json!(values)
            } else {
                json!(values.into_iter().next().unwrap_or_default())
            },
        );
    }
    f.insert("PROPERTY_VALUES".into(), Value::Object(props));
    f
}

/// "Raw" HTML in texts only for an administrator: otherwise an editor could
/// insert a script that would run for the administrator on a site page.
fn html_trust(page: &Page<'_>) -> HtmlTrust {
    if page.viewer.is_admin() {
        HtmlTrust::Raw
    } else {
        HtmlTrust::Clean
    }
}

/// A new record form with the fields of element `id` (`action=copy`).
pub(super) fn copy_url(ib: &IblockCtx<'_>, id: i64) -> String {
    format!("{}&action=copy", ib.edit_url(Some(id)))
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let ib = iblock::load(page).await?;
    let id = page.req.query.int("ID").filter(|id| *id > 0);
    let loaded = match id {
        Some(id) => Some(from_db(page, &ib, id).await?.ok_or(AdminError::NotFound)?),
        None => None,
    };
    // A copy is a new record: the original element only fills the form.
    let copy = id.is_some() && page.req.query.get("action") == Some("copy");
    let (id, current, source) = if copy {
        (None, None, loaded)
    } else {
        (id, loaded, None)
    };
    if !page.req.is_post() {
        let mut values = current.or(source).unwrap_or_default();
        if copy {
            // The external code is unique within the infoblock: the copy gets its own.
            values.fields.insert("XML_ID".into(), json!(""));
        }
        let form = view(page, &ib, id, &values, Vec::new()).await?;
        return page.form(&form).await;
    }
    if !ib.can_write() {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    if form.text("action") == "delete" {
        return element_site::delete(page, &ib, id).await;
    }
    let sizes = if super::element_catalog::applies(page, ib.id).await? {
        match super::element_catalog::parse(form) {
            Ok(sizes) => Some(sizes),
            Err(errors) => {
                let view = view(page, &ib, id, &from_form(form), errors).await?;
                return page.form(&view).await;
            }
        }
    } else {
        None
    };
    let result = page
        .admin
        .app
        .save_element_as(id, fields(&ib, form, current.as_ref()), html_trust(page))
        .await;
    let saved = match result {
        Ok(Some(saved)) => saved,
        Ok(None) => return Err(AdminError::NotFound),
        Err(message) => {
            let mut values = from_form(form);
            if let Some(c) = &current {
                for key in ["DATE_CREATE", "TIMESTAMP_X", "DETAIL_PAGE_URL"] {
                    values.fields.insert(
                        key.into(),
                        c.fields.get(key).cloned().unwrap_or(Value::Null),
                    );
                }
            }
            let view = view(page, &ib, id, &values, split_errors(&message)).await?;
            return page.form(&view).await;
        }
    };
    if let Some(sizes) = &sizes {
        bystrex_db::sale::delivery::set_sizes(page.db, saved, sizes).await?;
    }
    let action = if id.is_some() {
        "element.update"
    } else {
        "element.add"
    };
    page.log("iblock", action, &ib.code, saved, form.text("NAME"))
        .await?;
    let to = if form.has("apply") {
        format!(
            "{}&saved=Y&tab={}",
            element_site::keep_back(page, ib.edit_url(Some(saved))),
            crate::urls::enc(&form.text("active_tab"))
        )
    } else if form.has("save_and_add") {
        ib.edit_url(None)
    } else {
        element_site::back(page).unwrap_or_else(|| ib.list_url())
    };
    Ok(see_other(&to))
}
