//! User form: tabs "User" and "Groups".
//! Without full permission on the main module a user changes only their own profile.

use axum::response::Response;
use bystrex_db::users::{self, Membership, UserInput};
use bystrex_db::{groups, sessions};

use super::Page;
use crate::auth::{self, MIN_PASSWORD};
use crate::error::AdminError;
use crate::params::Params;
use crate::see_other;
use crate::urls;
use crate::view::{Field, FormView, Link, Tab};

/// Minimum login length.
const MIN_LOGIN: usize = 3;

fn edit_url(id: i64) -> String {
    format!("{}?ID={id}", urls::page("user_edit.php"))
}

fn input_from(form: &Params) -> UserInput {
    UserInput {
        login: form.text("LOGIN"),
        email: form.text("EMAIL"),
        name: form.text("NAME"),
        last_name: form.text("LAST_NAME"),
        second_name: form.text("SECOND_NAME"),
        active: form.flag("ACTIVE"),
        blocked: form.flag("BLOCKED"),
    }
}

/// Groups from the form: the `GROUP_ID[]` checkbox and the period `GROUP_FROM[id]`, `GROUP_TO[id]`.
fn memberships_from(form: &Params) -> Vec<Membership> {
    let from = form.nested("GROUP_FROM");
    let to = form.nested("GROUP_TO");
    let pick = |list: &[(String, Vec<String>)], id: &str| {
        list.iter()
            .find(|(k, _)| k == id)
            .and_then(|(_, v)| v.first().cloned())
            .filter(|v| !v.trim().is_empty())
    };
    form.all("GROUP_ID[]")
        .into_iter()
        .filter_map(|id| {
            Some(Membership {
                group_id: id.parse().ok()?,
                active_from: pick(&from, id),
                active_to: pick(&to, id),
            })
        })
        .collect()
}

async fn validate(
    page: &Page<'_>,
    id: Option<i64>,
    input: &UserInput,
    form: &Params,
) -> Result<Vec<String>, AdminError> {
    let mut errors = Vec::new();
    if input.login.chars().count() < MIN_LOGIN {
        errors.push(format!(
            "The login must be at least {MIN_LOGIN} characters."
        ));
    } else if users::login_taken(page.db, &input.login, id).await? {
        errors.push(format!(
            "A user with login \"{}\" already exists.",
            input.login
        ));
    }
    if !input.email.is_empty() && !input.email.contains('@') {
        errors.push("Invalid e-mail address.".into());
    }
    let password = form.get("NEW_PASSWORD").unwrap_or_default();
    if id.is_none() || !password.is_empty() {
        if password.chars().count() < MIN_PASSWORD {
            errors.push(format!(
                "The password must be at least {MIN_PASSWORD} characters."
            ));
        } else if form.get("NEW_PASSWORD_CONFIRM").unwrap_or_default() != password {
            errors.push("The password and confirmation do not match.".into());
        }
    }
    if id == Some(page.viewer.user.id) {
        if !input.active || input.blocked {
            errors.push("You cannot deactivate or block your own account.".into());
        }
        if errors.is_empty() {
            errors.extend(super::user_reauth::check(page, &input.login, &input.email, form).await?);
        }
    }
    Ok(errors)
}

async fn view(
    page: &Page<'_>,
    id: Option<i64>,
    input: &UserInput,
    members: &[Membership],
    manage_groups: bool,
    errors: Vec<String>,
) -> Result<FormView, AdminError> {
    let mut main = Vec::new();
    if let Some(user) = match id {
        Some(id) => users::by_id(page.db, id).await?,
        None => None,
    } {
        main.push(Field::readonly("Registration date", user.created_at));
        main.push(Field::readonly("Update date", user.updated_at));
        main.push(Field::readonly(
            "Last sign-in",
            user.last_login.unwrap_or_default(),
        ));
    }
    main.extend([
        Field::new("checkbox", "ACTIVE", "Active").checked(input.active),
        Field::new("checkbox", "BLOCKED", "Blocked").checked(input.blocked),
        Field::new("text", "NAME", "Name").value(&input.name),
        Field::new("text", "LAST_NAME", "Last name").value(&input.last_name),
        Field::new("text", "SECOND_NAME", "Middle name").value(&input.second_name),
        Field::new("text", "EMAIL", "E-Mail").value(&input.email),
        Field::new("text", "LOGIN", "Login")
            .value(&input.login)
            .required(true)
            .hint(format!("at least {MIN_LOGIN} characters")),
        Field::new("password", "NEW_PASSWORD", "New password")
            .required(id.is_none())
            .hint(format!("at least {MIN_PASSWORD} characters")),
        Field::new("password", "NEW_PASSWORD_CONFIRM", "Password confirmation")
            .required(id.is_none()),
    ]);
    if id.is_some() && id == Some(page.viewer.user.id) {
        main.push(
            Field::new("password", super::user_reauth::FIELD, "Current password")
                .hint("required to change the login, e-mail or password"),
        );
    }
    let mut tabs = vec![Tab::new("user", "User", main)];
    if manage_groups {
        let mut fields = Vec::new();
        for g in groups::list(page.db).await? {
            if g.id == groups::EVERYONE {
                continue;
            }
            let member = members.iter().find(|m| m.group_id == g.id);
            let mut field = Field::new("group", "GROUP_ID[]", g.name).value(g.id.to_string());
            if let Some(m) = member {
                field = field.values(vec![
                    "Y".into(),
                    m.active_from.clone().unwrap_or_default(),
                    m.active_to.clone().unwrap_or_default(),
                ]);
            }
            fields.push(field);
        }
        tabs.push(Tab::new("groups", "Groups", fields));
    }
    if let Some(id) = id {
        tabs.extend(super::user_socserv::tab(page, id).await?);
    }
    let title = match id {
        Some(_) => format!("User \"{}\"", input.login),
        None => "New user".to_owned(),
    };
    Ok(FormView {
        title,
        tabs,
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("User list", urls::page("user_admin.php"))],
        back_url: if manage_groups {
            urls::page("user_admin.php")
        } else {
            urls::BASE.into()
        },
        save_and_add: false,
        active_tab: page
            .req
            .form
            .get("active_tab")
            .or(page.req.query.get("tab"))
            .unwrap_or("user")
            .to_owned(),
        hidden: Vec::new(),
        multipart: false,
        readonly: false,
    })
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    let main = groups::module_letter(page.db, &page.viewer.groups, "main").await?;
    let id = page.req.query.int("ID").filter(|id| *id > 0);
    let own = id == Some(page.viewer.user.id);
    let manage = main >= groups::FULL_MODULE;
    // Own profile: with "Edit own profile" (P) permission and above.
    let allowed =
        manage || (own && main >= 'P') || (id.is_some() && main >= 'R' && !page.req.is_post());
    if !allowed {
        return Err(AdminError::Forbidden);
    }
    let existing = match id {
        Some(id) => Some(
            users::by_id(page.db, id)
                .await?
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let input = existing.as_ref().map_or(
            UserInput {
                active: true,
                ..UserInput::default()
            },
            |u| UserInput {
                login: u.login.clone(),
                email: u.email.clone(),
                name: u.name.clone(),
                last_name: u.last_name.clone(),
                second_name: u.second_name.clone(),
                active: u.active,
                blocked: u.blocked,
            },
        );
        let members = match id {
            Some(id) => users::memberships(page.db, id).await?,
            None => Vec::new(),
        };
        let form = view(page, id, &input, &members, manage, Vec::new()).await?;
        return page.form(&form).await;
    }

    let form = &page.req.form;
    let mut input = input_from(form);
    if !manage {
        // Own profile: only an administrator changes activity and blocking.
        if let Some(u) = &existing {
            input.active = u.active;
            input.blocked = u.blocked;
        }
    }
    let mut members = memberships_from(form);
    if own && page.viewer.is_admin() && !members.iter().any(|m| m.group_id == groups::ADMINS) {
        members.push(Membership {
            group_id: groups::ADMINS,
            active_from: None,
            active_to: None,
        });
    }
    let errors = validate(page, id, &input, form).await?;
    if !errors.is_empty() {
        let view = view(page, id, &input, &members, manage, errors).await?;
        return page.form(&view).await;
    }
    let password = form.get("NEW_PASSWORD").unwrap_or_default();
    let hash = if password.is_empty() {
        None
    } else {
        Some(auth::hash_password_async(password.to_owned()).await?)
    };
    let saved = users::save(page.db, id, &input, hash.as_deref()).await?;
    if manage {
        users::set_memberships(page.db, saved, &members).await?;
    }
    if id.is_some() {
        super::user_socserv::apply(page, saved).await?;
    }
    if id.is_some() && !own && (hash.is_some() || !input.active || input.blocked) {
        sessions::delete_for_user(page.db, saved).await?;
    }
    // Own password changed: other sessions are closed, the current one stays.
    if own && hash.is_some() {
        sessions::delete_others(page.db, saved, &auth::token_hash(&page.viewer.token)).await?;
    }
    let action = if id.is_some() {
        "user.update"
    } else {
        "user.add"
    };
    page.log("main", action, "user", saved, &input.login)
        .await?;
    let to = if form.has("apply") || !manage {
        format!("{}&saved=Y", edit_url(saved))
    } else {
        urls::page("user_admin.php")
    };
    Ok(see_other(&to))
}
