//! Group form: "Parameters" and "Access", a permission letter per module.

use axum::response::Response;
use bystrex_db::groups::{self, GroupInput};

use super::Page;
use crate::error::AdminError;
use crate::rights::{self, ModuleRights};
use crate::see_other;
use crate::urls;
use crate::view::{Choice, Field, FormView, Link, Tab};

fn input_from(page: &Page<'_>) -> GroupInput {
    let form = &page.req.form;
    GroupInput {
        code: Some(form.text("STRING_ID")).filter(|c| !c.is_empty()),
        name: form.text("NAME"),
        description: form.text("DESCRIPTION"),
        active: form.flag("ACTIVE"),
        sort: form.int("C_SORT").unwrap_or(100),
    }
}

fn rights_from(page: &Page<'_>, modules: &[ModuleRights]) -> Vec<(String, String)> {
    page.req
        .form
        .nested("RIGHTS")
        .into_iter()
        .filter(|(module, _)| modules.iter().any(|m| &m.code == module))
        .filter_map(|(module, values)| {
            let letter = values.into_iter().next()?;
            (!letter.is_empty()).then_some((module, letter))
        })
        .collect()
}

async fn validate(
    page: &Page<'_>,
    id: Option<i64>,
    input: &GroupInput,
) -> Result<Vec<String>, AdminError> {
    let mut errors = Vec::new();
    if input.name.is_empty() {
        errors.push("The group name is not specified.".to_owned());
    }
    if let Some(code) = &input.code {
        let valid = code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            errors.push(
                "The symbolic ID may contain only ASCII letters, digits, \"_\" and \"-\".".into(),
            );
        } else if groups::list(page.db)
            .await?
            .iter()
            .any(|g| Some(g.id) != id && g.code.as_deref() == Some(code.as_str()))
        {
            errors.push(format!("A group with ID \"{code}\" already exists."));
        }
    }
    Ok(errors)
}

fn view(
    page: &Page<'_>,
    id: Option<i64>,
    input: &GroupInput,
    rights: &[(String, String)],
    errors: Vec<String>,
) -> FormView {
    let mut params = Vec::new();
    if let Some(id) = id {
        params.push(Field::readonly("ID", id.to_string()));
    }
    params.extend([
        Field::new("checkbox", "ACTIVE", "Active").checked(input.active),
        Field::new("number", "C_SORT", "Sort order").value(input.sort.to_string()),
        Field::new("text", "NAME", "Name")
            .value(&input.name)
            .required(true),
        Field::new("text", "STRING_ID", "Symbolic ID")
            .value(input.code.clone().unwrap_or_default()),
        Field::new("textarea", "DESCRIPTION", "Description").value(&input.description),
    ]);
    let mut access = Vec::new();
    if id == Some(groups::ADMINS) {
        access.push(Field::readonly(
            "Permissions",
            "Administrators have full access to all modules; this is not configurable.",
        ));
    } else {
        for module in rights::modules(page.site) {
            let current = rights
                .iter()
                .find(|(m, _)| *m == module.code)
                .map(|(_, l)| l.clone())
                .unwrap_or_default();
            access.push(
                Field::new("select", format!("RIGHTS[{}]", module.code), module.title)
                    .options(
                        module
                            .levels
                            .iter()
                            .map(|(l, t)| Choice::new(l.clone(), format!("[{l}] {t}")))
                            .collect(),
                    )
                    .value(current)
                    .empty("< default >"),
            );
        }
    }
    FormView {
        title: match id {
            Some(_) => format!("Group \"{}\"", input.name),
            None => "New group".into(),
        },
        tabs: vec![
            Tab::new("params", "Parameters", params),
            Tab::new("access", "Access", access),
        ],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Group list", urls::page("group_admin.php"))],
        back_url: urls::page("group_admin.php"),
        save_and_add: false,
        active_tab: page
            .req
            .form
            .get("active_tab")
            .or(page.req.query.get("tab"))
            .unwrap_or("params")
            .to_owned(),
        hidden: Vec::new(),
        multipart: false,
        readonly: false,
    }
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let letter = page.require_main('R').await?;
    let id = page.req.query.int("ID").filter(|id| *id > 0);
    let existing = match id {
        Some(id) => Some(
            groups::by_id(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        if id.is_none() && letter < groups::FULL_MODULE {
            return Err(AdminError::Forbidden);
        }
        let input = existing.map_or(
            GroupInput {
                active: true,
                sort: 100,
                ..GroupInput::default()
            },
            |g| GroupInput {
                code: g.code,
                name: g.name,
                description: g.description,
                active: g.active,
                sort: g.sort,
            },
        );
        let rights = match id {
            Some(id) => groups::module_rights(page.db, id).await?,
            None => Vec::new(),
        };
        return page
            .form(&view(page, id, &input, &rights, Vec::new()))
            .await;
    }
    if letter < groups::FULL_MODULE {
        return Err(AdminError::Forbidden);
    }
    let mut input = input_from(page);
    let rights = rights_from(page, &rights::modules(page.site));
    if matches!(id, Some(groups::ADMINS | groups::EVERYONE)) {
        // System groups are always active.
        input.active = true;
    }
    let errors = validate(page, id, &input).await?;
    if !errors.is_empty() {
        return page.form(&view(page, id, &input, &rights, errors)).await;
    }
    let saved = groups::save(page.db, id, &input).await?;
    if saved != groups::ADMINS {
        groups::set_module_rights(page.db, saved, &rights).await?;
    }
    let action = if id.is_some() {
        "group.update"
    } else {
        "group.add"
    };
    page.log("main", action, "group", saved, &input.name)
        .await?;
    let to = if page.req.form.has("apply") {
        let tab = page.req.form.text("active_tab");
        format!(
            "{}&saved=Y&tab={}",
            super::groups::edit_url(saved),
            urls::enc(&tab)
        )
    } else {
        urls::page("group_admin.php")
    };
    Ok(see_other(&to))
}
