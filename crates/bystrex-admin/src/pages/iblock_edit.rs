//! Infoblock settings: `iblock_edit.php?type=…&ID=…`.
//! Saving writes `schema/<code>.toml`, the same file people write by hand, checks
//! it like `bystrex check` and applies the schema like `bystrex schema apply`. A change
//! that would lose property values requires confirmation.

use axum::response::Response;
use bystrex_core::schema::{is_code, IblockHeader, IblockSchema, PropertySchema};
use bystrex_core::schema_file::{manual_path, SchemaFile};
use bystrex_db::schema_plan::{self, Action, SchemaChange};
use bystrex_db::{groups, iblocks};

use super::iblocks::own_file;
use super::schema_files::{self as sf, iblock_edit_url, iblocks_url};
use super::{iblock_form, iblock_props, Page};
use crate::error::AdminError;
use crate::see_other;
use crate::view::{Field, FormView, Link, Tab};

/// What the form shows.
struct State {
    header: IblockHeader,
    own: Vec<PropertySchema>,
    auto: Vec<PropertySchema>,
    db_id: Option<i64>,
    existing: bool,
    /// The hand-written schema file: landing pages and other things not in the form are kept in it.
    manual: SchemaFile,
    file: String,
}

fn describe(c: &SchemaChange) -> String {
    let prop = c.property.clone().unwrap_or_default();
    match c.action {
        Action::RemoveProperty => format!(
            "Property {prop} is being deleted: the values of elements ({}) will be lost.",
            c.lost
        ),
        _ => format!(
            "Property {prop} ({}): the values of elements ({}) do not fit the new description and will be lost.",
            c.fields.join(", "),
            c.lost
        ),
    }
}

fn view(
    page: &Page<'_>,
    s: &State,
    errors: Vec<String>,
    confirm: bool,
    editable: bool,
) -> FormView {
    let project = &page.site.project;
    let references: Vec<String> = project.references.iter().map(|r| r.code.clone()).collect();
    let (mut props, hidden) = iblock_props::tab(&s.own, &s.auto, &references);
    if confirm {
        props.insert(
            0,
            Field::new(
                "checkbox",
                "CONFIRM_DESTRUCTIVE",
                "I confirm: delete values that do not fit the new schema",
            ),
        );
    }
    let type_id = s
        .header
        .type_id
        .clone()
        .unwrap_or_else(|| s.header.code.clone());
    let mut links = vec![Link::new("Infoblock list", iblocks_url(&type_id))];
    if let Some(id) = s.db_id {
        links.push(Link::new(
            "Elements",
            crate::urls::element_list(id, &type_id),
        ));
    }
    let notice = if !editable && s.existing && !own_file(&s.file) {
        Some(format!(
            "The infoblock is described in a module ({}) and changes only in its files.",
            s.file
        ))
    } else {
        (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into())
    };
    let active = if confirm {
        "edit4"
    } else {
        page.req
            .form
            .get("active_tab")
            .or(page.req.query.get("tab"))
            .unwrap_or("edit1")
    };
    FormView {
        title: if s.existing {
            format!("Information block \"{}\": settings", s.header.name)
        } else {
            "New information block".into()
        },
        tabs: vec![
            Tab::new(
                "edit1",
                "Infoblock",
                iblock_form::main_tab(
                    &s.header,
                    s.db_id,
                    s.existing,
                    &project.all_iblock_types(),
                    &project.config.sites,
                ),
            ),
            Tab::new("edit2", "SEO", iblock_form::seo_tab(&s.header)),
            Tab::new("edit3", "Fields", iblock_form::fields_tab(&s.header)),
            Tab::new("edit4", "Properties", props),
        ],
        errors,
        notice,
        links,
        back_url: iblocks_url(&type_id),
        active_tab: active.to_owned(),
        hidden,
        ..FormView::default()
    }
}

async fn load(page: &Page<'_>) -> Result<State, AdminError> {
    let project = &page.site.project;
    let type_id = page.req.query.text("type");
    let Some(id) = page.req.query.int("ID").filter(|id| *id > 0) else {
        return Ok(State {
            header: iblock_form::new_header(&type_id),
            own: Vec::new(),
            auto: Vec::new(),
            db_id: None,
            existing: false,
            manual: SchemaFile::default(),
            file: String::new(),
        });
    };
    let row = iblocks::list(page.db)
        .await?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or(AdminError::NotFound)?;
    let schema = project.iblock(&row.code).ok_or(AdminError::NotFound)?;
    let manual = std::fs::read_to_string(manual_path(&project.root, &row.code))
        .ok()
        .and_then(|text| SchemaFile::parse(&text).ok())
        .unwrap_or_default();
    let own = manual.properties.clone();
    let auto = schema
        .properties
        .iter()
        .filter(|p| !own.iter().any(|o| o.code == p.code))
        .cloned()
        .collect();
    Ok(State {
        header: schema.header.clone(),
        own,
        auto,
        db_id: Some(id),
        existing: true,
        manual,
        file: schema.file.clone(),
    })
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = sf::require(page, 'R').await?;
    let mut state = load(page).await?;
    let editable = letter >= groups::FULL_MODULE && (!state.existing || own_file(&state.file));
    if !page.req.is_post() {
        return page
            .form(&view(page, &state, Vec::new(), false, editable))
            .await;
    }
    if !editable {
        return Err(AdminError::Forbidden);
    }
    let project = page.site.project.clone();
    let form = &page.req.form;
    let code = if state.existing {
        state.header.code.clone()
    } else {
        form.text("CODE")
    };
    let header = iblock_form::header_from(form, &state.header, code.clone(), &project.config.sites);
    let (props, mut errors) = iblock_props::from_form(form, &state.own);
    let references: Vec<String> = project.references.iter().map(|r| r.code.clone()).collect();
    if !state.existing {
        if !is_code(&code) {
            errors.push("Symbolic code: ASCII letters, digits and _ are allowed, not starting with a digit.".into());
        } else if project.iblock(&code).is_some()
            || references.contains(&code)
            || manual_path(&project.root, &code).exists()
        {
            errors.push(format!("Code \"{code}\" is already taken."));
        }
    }
    if header.name.is_empty() {
        errors.push("The name is not filled in.".into());
    }
    let mut properties = props.clone();
    properties.extend(
        state
            .auto
            .iter()
            .filter(|a| !props.iter().any(|p| p.code == a.code))
            .cloned(),
    );
    let schema = IblockSchema {
        header: header.clone(),
        properties,
        landings: state.manual.landings.clone(),
        file: format!("schema/{code}.toml"),
    };
    if errors.is_empty() {
        errors.extend(schema.problems(&references));
    }
    let mut confirm = false;
    if errors.is_empty() {
        let pending: Vec<SchemaChange> = schema_plan::plan_iblock(page.db, &schema)
            .await?
            .into_iter()
            .filter(|c| c.destructive)
            .collect();
        if !pending.is_empty() && !form.flag("CONFIRM_DESTRUCTIVE") {
            errors.extend(pending.iter().map(describe));
            confirm = true;
        }
    }
    let file = SchemaFile {
        iblock: Some(header.clone()),
        properties: props.clone(),
        ..state.manual.clone()
    };
    if errors.is_empty() {
        let text = file
            .to_manual_toml()
            .map_err(|e| AdminError::Internal(e.to_string()))?;
        let text = format!(
            "# Infoblock \"{}\". The file is edited by hand and in the admin: Content → Infoblocks.\n\n{text}",
            header.name
        );
        let path = manual_path(&project.root, &code);
        match sf::save(page, &[(&path, Some(text))]).await? {
            Err(found) => errors = found,
            Ok(site) => {
                if form.flag("CONFIRM_DESTRUCTIVE") {
                    if let Some(applied) = site.project.iblock(&code) {
                        let dirs = site.project.config.site_dirs();
                        schema_plan::apply_iblock(page.db, applied, &dirs, true).await?;
                    }
                }
            }
        }
    }
    if !errors.is_empty() {
        state.header = header;
        state.own = props;
        return page
            .form(&view(page, &state, errors, confirm, editable))
            .await;
    }
    let action = if state.existing {
        "iblock.update"
    } else {
        "iblock.add"
    };
    page.log("iblock", action, "iblock", &code, &header.name)
        .await?;
    let type_id = header.type_id.clone().unwrap_or_else(|| code.clone());
    let saved = iblocks::by_code(page.db, &code).await?.map(|r| r.id);
    let to = if form.has("apply") {
        format!(
            "{}&saved=Y&tab={}",
            iblock_edit_url(&type_id, saved),
            crate::urls::enc(&form.text("active_tab"))
        )
    } else {
        iblocks_url(&type_id)
    };
    Ok(see_other(&to))
}
