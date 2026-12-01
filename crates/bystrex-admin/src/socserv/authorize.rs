//! `CSocServAuth::AuthorizeUser`: by the service profile, either
//! log in, link to the logged-in user or register.
//!
//! Differences from 1C-Bitrix, chosen for security: a link that
//! belongs to another user is not transferred (error 1); registration through
//! services is off by default.

use bystrex_core::socserv::{
    Profile, Settings, AUTHORISATION_ERROR, EXTERNAL_AUTH_ID, REGISTRATION_DENY,
};
use bystrex_db::socserv::{self, LinkInput};
use bystrex_db::users::{self, Membership, UserInput};
use bystrex_db::{Db, DbError};

/// The outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Log in as the user; `true` means it was just created.
    Login(i64, bool),
    /// The service is linked to the logged-in user.
    Linked,
    /// Error code for `auth_service_error`.
    Error(u8),
}

fn denied(groups: &[i64], deny: &[i64]) -> bool {
    groups.iter().any(|g| deny.contains(g))
}

fn link_input<'a>(service: &'a str, p: &'a Profile) -> LinkInput<'a> {
    LinkInput {
        service,
        xml_id: &p.xml_id,
        login: &p.login,
        name: &p.name,
        last_name: &p.last_name,
        email: &p.email,
    }
}

/// The user may log in: active, not blocked, login is not banned for their groups.
async fn may_login(db: &Db, settings: &Settings, user: i64) -> Result<bool, DbError> {
    let Some(row) = users::by_id(db, user).await? else {
        return Ok(false);
    };
    let groups = users::active_groups(db, user).await?;
    Ok(row.active && !row.blocked && !denied(&groups, &settings.group_deny_auth()))
}

/// A free login: `YA_1`, then `YA_1_2`, `YA_1_3`…
async fn free_login(db: &Db, login: &str) -> Result<String, DbError> {
    let mut candidate = login.to_owned();
    let mut n = 1;
    while users::login_taken(db, &candidate, None).await? {
        n += 1;
        candidate = format!("{login}_{n}");
    }
    Ok(candidate)
}

/// Login or linking. `viewer` is the logged-in user, their groups and whether
/// the login is fresh: only a recently opened session may add a new link, otherwise
/// someone else's session would turn into a permanent passwordless login.
pub(crate) async fn run(
    db: &Db,
    settings: &Settings,
    service: &str,
    profile: &Profile,
    viewer: Option<(i64, &[i64], bool)>,
) -> Result<Outcome, DbError> {
    let input = link_input(service, profile);
    let link = socserv::find(db, service, &profile.xml_id).await?;

    if let Some((user, groups, fresh)) = viewer {
        if denied(groups, &settings.group_deny_split()) {
            return Ok(Outcome::Error(REGISTRATION_DENY));
        }
        return Ok(match link {
            Some(l) if l.user_id == user => {
                socserv::refresh(db, l.id, &input).await?;
                Outcome::Linked
            }
            // Another user's link is not transferred: otherwise the logged-in user could take over their login.
            Some(_) => Outcome::Error(AUTHORISATION_ERROR),
            None if !fresh => Outcome::Error(REGISTRATION_DENY),
            None => {
                socserv::add(db, user, &input, true).await?;
                Outcome::Linked
            }
        });
    }

    if let Some(l) = link {
        if !may_login(db, settings, l.user_id).await? {
            return Ok(Outcome::Error(AUTHORISATION_ERROR));
        }
        socserv::refresh(db, l.id, &input).await?;
        return Ok(Outcome::Login(l.user_id, false));
    }

    // A migrated user without a link: XML_ID and EXTERNAL_AUTH_ID match.
    if let Some(user) = socserv::find_user(db, service, EXTERNAL_AUTH_ID, &profile.xml_id).await? {
        if !may_login(db, settings, user).await? {
            return Ok(Outcome::Error(AUTHORISATION_ERROR));
        }
        socserv::add(db, user, &input, true).await?;
        return Ok(Outcome::Login(user, false));
    }

    // Groups from the settings that exist on the site: the file may have been edited by hand.
    let existing: Vec<i64> = bystrex_db::groups::list(db)
        .await?
        .iter()
        .map(|g| g.id)
        .collect();
    let groups: Vec<i64> = settings
        .new_user_groups()
        .into_iter()
        .filter(|g| existing.contains(g))
        .collect();
    if !settings.allow_registration() || denied(&groups, &settings.group_deny_auth()) {
        return Ok(Outcome::Error(REGISTRATION_DENY));
    }
    let user = UserInput {
        login: free_login(db, &profile.login).await?,
        email: profile.email.clone(),
        name: profile.name.clone(),
        last_name: profile.last_name.clone(),
        active: true,
        ..UserInput::default()
    };
    // No password: login is possible only through the service.
    let id = users::save(db, None, &user, None).await?;
    socserv::set_external(db, id, EXTERNAL_AUTH_ID, &profile.xml_id).await?;
    let list: Vec<Membership> = groups
        .into_iter()
        .map(|group_id| Membership {
            group_id,
            active_from: None,
            active_to: None,
        })
        .collect();
    users::set_memberships(db, id, &list).await?;
    socserv::add(db, id, &input, false).await?;
    Ok(Outcome::Login(id, true))
}
