//! Section form: tabs "Section", "SEO", "Advanced".
//! Field names follow 1C-Bitrix (`IBLOCK_SECTION_ID`, `SECTION_META_TITLE`, ...).

use axum::response::Response;
use bystrex_core::translit::CodeSettings;
use bystrex_db::section_write::{self, SectionInput};
use bystrex_db::sections::{self, SectionRow};

use super::iblock::{self, IblockCtx};
use super::sections::schema;
use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::urls;
use crate::view::{Choice, Field, FormView, Link, Tab};

/// Section code transliteration settings, if enabled in the infoblock.
fn translit<'a>(ib: &IblockCtx<'a>) -> Option<&'a CodeSettings> {
    ib.schema
        .and_then(|s| s.header.section_code_translit.as_ref())
}

fn code_field(code: &str, from_name: bool) -> Field {
    let field = Field::new("text", "CODE", "Symbolic code").value(code);
    if from_name {
        field.hint("empty means from the name")
    } else {
        field
    }
}

pub(crate) fn input_of(row: &SectionRow) -> SectionInput {
    SectionInput {
        iblock_id: row.iblock_id,
        parent_id: row.parent_id,
        name: row.name.clone(),
        code: row.code.clone(),
        xml_id: row.xml_id.clone(),
        sort: row.sort,
        active: row.active,
        description: row.description.clone(),
        seo_title: row.seo_title.clone(),
        seo_description: row.seo_description.clone(),
        seo_h1: row.seo_h1.clone(),
        seo_keywords: row.seo_keywords.clone(),
    }
}

fn input_from(form: &Params, iblock_id: i64) -> SectionInput {
    let opt = |key: &str| Some(form.text(key)).filter(|v| !v.is_empty());
    SectionInput {
        iblock_id,
        parent_id: form.int("IBLOCK_SECTION_ID").filter(|p| *p > 0),
        name: form.text("NAME"),
        code: form.text("CODE"),
        xml_id: opt("XML_ID"),
        sort: form.int("SORT").unwrap_or(500),
        active: form.flag("ACTIVE"),
        description: opt("DESCRIPTION"),
        seo_title: opt("SECTION_META_TITLE"),
        seo_description: opt("SECTION_META_DESCRIPTION"),
        seo_h1: opt("SECTION_PAGE_TITLE"),
        seo_keywords: opt("SECTION_META_KEYWORDS"),
    }
}

async fn view(
    page: &Page<'_>,
    ib: &IblockCtx<'_>,
    id: Option<i64>,
    v: &SectionInput,
    url: Option<String>,
    errors: Vec<String>,
) -> Result<FormView, AdminError> {
    let text = |name: &str, label: &str, value: &Option<String>| {
        Field::new("text", name, label).value(value.clone().unwrap_or_default())
    };
    // The parent is any section except the section itself and its subsections.
    let own = match id {
        Some(id) => section_write::subtree(page.db, id).await?,
        None => Vec::new(),
    };
    let mut parents = vec![Choice::new("0", "Top level")];
    parents.extend(
        iblock::section_choices(page, ib.id)
            .await?
            .into_iter()
            .filter(|c| !own.iter().any(|o| o.to_string() == c.value)),
    );
    let mut main = Vec::new();
    if let Some(id) = id {
        main.push(Field::readonly("ID", id.to_string()));
    }
    main.extend([
        Field::new("checkbox", "ACTIVE", "Section is active").checked(v.active),
        Field::new("select", "IBLOCK_SECTION_ID", "Parent section")
            .options(parents)
            .value(v.parent_id.unwrap_or(0).to_string()),
        Field::new("text", "NAME", "Name")
            .value(&v.name)
            .required(true),
        code_field(&v.code, id.is_none() && translit(ib).is_some()),
        Field::new("textarea", "DESCRIPTION", "Description")
            .value(v.description.clone().unwrap_or_default()),
    ]);
    let seo = vec![
        text(
            "SECTION_META_TITLE",
            "Browser window title (META TITLE)",
            &v.seo_title,
        )
        .hint("empty means from the infoblock SEO template"),
        text(
            "SECTION_META_KEYWORDS",
            "Keywords (META KEYWORDS)",
            &v.seo_keywords,
        ),
        text(
            "SECTION_META_DESCRIPTION",
            "Description (META DESCRIPTION)",
            &v.seo_description,
        ),
        text("SECTION_PAGE_TITLE", "Section heading", &v.seo_h1),
    ];
    let extra = vec![
        Field::new("number", "SORT", "Sort").value(v.sort.to_string()),
        text("XML_ID", "External code", &v.xml_id),
    ];
    let mut links = vec![Link::new(
        "Section list",
        urls::section_list(ib.id, &ib.type_id, v.parent_id),
    )];
    if let Some(url) = url.filter(|u| !u.is_empty()) {
        links.push(Link::new("View on site", url));
    }
    Ok(FormView {
        title: match id {
            Some(_) => format!("{}: section \"{}\": editing", ib.name, v.name),
            None => format!("{}: adding a section", ib.name),
        },
        tabs: vec![
            Tab::new("edit1", "Section", main),
            Tab::new("edit2", "SEO", seo),
            Tab::new("edit3", "Additional", extra),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links,
        back_url: urls::section_list(ib.id, &ib.type_id, v.parent_id),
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

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let ib = iblock::load(page).await?;
    let id = page.req.query.int("ID").filter(|id| *id > 0);
    let current = match id {
        Some(id) => {
            let row = sections::by_id(page.db, id)
                .await?
                .filter(|r| r.iblock_id == ib.id)
                .ok_or(AdminError::NotFound)?;
            Some(row)
        }
        None => None,
    };
    let url = current.as_ref().and_then(|r| r.url.clone());
    if !page.req.is_post() {
        let input = current.as_ref().map_or_else(
            || SectionInput {
                iblock_id: ib.id,
                parent_id: page.req.query.int("IBLOCK_SECTION_ID").filter(|p| *p > 0),
                sort: 500,
                active: true,
                ..SectionInput::default()
            },
            input_of,
        );
        let form = view(page, &ib, id, &input, url, Vec::new()).await?;
        return page.form(&form).await;
    }
    if !ib.can_write() {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let mut input = input_from(form, ib.id);
    if let Some(settings) = translit(&ib).filter(|_| id.is_none() && input.code.trim().is_empty()) {
        input.code = settings.code(&input.name);
    }
    let sites = page.site.project.config.site_dirs();
    let saved = match section_write::save(page.db, id, &input, schema(&ib)?, &sites).await? {
        Ok(saved) => saved,
        Err(errors) => {
            let view = view(page, &ib, id, &input, url, errors).await?;
            return page.form(&view).await;
        }
    };
    let action = if id.is_some() {
        "section.update"
    } else {
        "section.add"
    };
    page.log("iblock", action, &ib.code, saved, &input.name)
        .await?;
    let to = if form.has("apply") {
        format!(
            "{}&saved=Y&tab={}",
            urls::section_edit(ib.id, &ib.type_id, Some(saved)),
            urls::enc(&form.text("active_tab"))
        )
    } else if form.has("save_and_add") {
        urls::section_edit(ib.id, &ib.type_id, None)
    } else {
        urls::section_list(ib.id, &ib.type_id, input.parent_id)
    };
    Ok(see_other(&to))
}
