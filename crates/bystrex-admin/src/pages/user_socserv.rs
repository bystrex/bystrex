//! The "Social services" tab in the user form: linked external services and their
//! removal. The original link of a user created by
//! logging in through a service cannot be removed, otherwise they could not log in.

use bystrex_core::socserv;
use bystrex_db::socserv as links;

use super::Page;
use crate::error::AdminError;
use crate::view::{Field, Grid, Tab};

fn del_key(id: i64) -> String {
    format!("SOCSERV_DEL_{id}")
}

/// The tab, if the user has links.
pub(super) async fn tab(page: &Page<'_>, user: i64) -> Result<Option<Tab>, AdminError> {
    let list = links::for_user(page.db, user).await?;
    if list.is_empty() {
        return Ok(None);
    }
    let rows = list
        .iter()
        .map(|l| {
            let service = socserv::provider(&l.service).map_or(l.service.as_str(), |p| p.name);
            let name = format!("{} {}", l.name, l.last_name).trim().to_owned();
            vec![
                Field::readonly("", service),
                Field::readonly("", &l.xml_id),
                Field::readonly(
                    "",
                    if name.is_empty() {
                        l.login.clone()
                    } else {
                        name
                    },
                ),
                Field::readonly("", &l.email),
                if l.can_delete {
                    Field::new("checkbox", del_key(l.id), "")
                } else {
                    Field::readonly("", "original")
                },
            ]
        })
        .collect();
    let grid = Grid {
        columns: ["Service", "ID in the service", "Name", "E-Mail", "Delete"]
            .iter()
            .map(|c| (*c).to_owned())
            .collect(),
        rows,
    };
    let field = Field::grid("Linked profiles", grid)
        .hint("sign-in via a checked service stops working after saving");
    Ok(Some(Tab::new("socserv", "Social services", vec![field])))
}

/// Removes the checked links.
pub(super) async fn apply(page: &Page<'_>, user: i64) -> Result<(), AdminError> {
    for l in links::for_user(page.db, user).await? {
        if page.req.form.flag(&del_key(l.id)) && links::delete(page.db, l.id, user).await? {
            page.log(socserv::MODULE, "socserv.unlink", "user", user, &l.service)
                .await?;
        }
    }
    Ok(())
}
