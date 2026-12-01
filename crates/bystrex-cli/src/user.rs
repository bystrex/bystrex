//! `bystrex user`: the first administrator and password changes without the control panel.

use std::io::BufRead;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Context};
use bystrex_admin::auth::{self, MIN_PASSWORD};
use bystrex_core::Project;
use bystrex_db::users::{self, Membership, UserInput};
use bystrex_db::{groups, sessions, Db};

use crate::commands::require_project;

/// Password from `BYSTREX_PASSWORD` or the first line of standard input.
fn read_password() -> anyhow::Result<String> {
    let password = match std::env::var("BYSTREX_PASSWORD") {
        Ok(p) => p,
        Err(_) => {
            eprintln!("Password (one line):");
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            line.trim_end_matches(['\r', '\n']).to_owned()
        }
    };
    if password.chars().count() < MIN_PASSWORD {
        bail!("the password must be at least {MIN_PASSWORD} characters");
    }
    Ok(password)
}

async fn open(root: &Path) -> anyhow::Result<Db> {
    require_project(root)?;
    let (project, _) = Project::load_lenient(root);
    Ok(Db::open(&project.db_path()).await?)
}

pub async fn add(root: &Path, login: &str, email: &str, admin: bool) -> anyhow::Result<ExitCode> {
    if login.chars().count() < 3 {
        bail!("the login must be at least 3 characters");
    }
    let db = open(root).await?;
    if users::login_taken(&db, login, None).await? {
        bail!(
            "user \"{login}\" already exists; to change the password: bystrex user passwd {login}"
        );
    }
    let password = read_password()?;
    let hash = auth::hash_password_async(password)
        .await
        .context("could not compute the password hash")?;
    let input = UserInput {
        login: login.to_owned(),
        email: email.to_owned(),
        active: true,
        ..UserInput::default()
    };
    let id = users::save(&db, None, &input, Some(&hash)).await?;
    if admin {
        let member = Membership {
            group_id: groups::ADMINS,
            active_from: None,
            active_to: None,
        };
        users::set_memberships(&db, id, &[member]).await?;
    }
    db.close().await;
    println!(
        "User {login} added (ID {id}){}. Sign in: /bitrix/admin/",
        if admin {
            ", group \"Administrators\""
        } else {
            ""
        }
    );
    Ok(ExitCode::SUCCESS)
}

pub async fn passwd(root: &Path, login: &str) -> anyhow::Result<ExitCode> {
    let db = open(root).await?;
    let Some(found) = users::credentials(&db, login).await? else {
        bail!("no user \"{login}\"");
    };
    let user = users::by_id(&db, found.id)
        .await?
        .context("the user disappeared while changing the password")?;
    let password = read_password()?;
    let hash = auth::hash_password_async(password)
        .await
        .context("could not compute the password hash")?;
    let input = UserInput {
        login: user.login,
        email: user.email,
        name: user.name,
        last_name: user.last_name,
        second_name: user.second_name,
        active: user.active,
        blocked: user.blocked,
    };
    users::save(&db, Some(found.id), &input, Some(&hash)).await?;
    sessions::delete_for_user(&db, found.id).await?;
    db.close().await;
    println!("Password of user {login} changed, open sessions closed.");
    Ok(ExitCode::SUCCESS)
}
