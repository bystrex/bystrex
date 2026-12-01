//! "Installed solutions" `partner_modules.php`: modules from `local/modules/`,
//! their versions and developers; enabling and disabling writes `[modules] disabled`
//! to `bystrex.toml` and reloads the site. `bystrex module` installs and removes modules.

use axum::response::Response;
use bystrex_core::package::set_enabled;
use bystrex_db::groups;

use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::view::{Cell, Column, ListView, Row, RowAction};

const COLUMNS: &[&str] = &["Name", "Code", "Version", "Date", "Developer", "State"];

async fn apply(page: &Page<'_>) -> Result<Vec<String>, AdminError> {
    let row = page.req.form.text("row_action");
    let Some((action, id)) = row.split_once(':') else {
        return Ok(Vec::new());
    };
    let known = page.site.project.packages.iter().any(|p| p.id() == id);
    if !known {
        return Err(AdminError::NotFound);
    }
    let enable = match action {
        "enable" => true,
        "disable" => false,
        _ => return Ok(Vec::new()),
    };
    set_enabled(page.admin.app.root(), id, enable)
        .map_err(|e| AdminError::Internal(format!("bystrex.toml not written: {e}")))?;
    let what = if enable {
        "module.enable"
    } else {
        "module.disable"
    };
    page.log("main", what, "module", id, id).await?;
    if let Err(error) = page.admin.app.reload().await {
        // Roll back: the site does not load with this module.
        set_enabled(page.admin.app.root(), id, !enable)
            .map_err(|e| AdminError::Internal(format!("bystrex.toml not written: {e}")))?;
        return Ok(vec![format!("Module {id} not enabled: {error}")]);
    }
    Ok(Vec::new())
}

pub(crate) async fn show(page: &Page<'_>) -> Result<Response, AdminError> {
    page.require_main(groups::FULL_MODULE).await?;
    let mut errors = Vec::new();
    if page.req.is_post() {
        errors = apply(page).await?;
        if errors.is_empty() {
            return Ok(see_other(&page.req.url()));
        }
    }
    let load_errors = page.admin.app.plugin_errors();
    let rows = page
        .site
        .project
        .packages
        .iter()
        .map(|p| {
            let info = &p.manifest.module;
            let mut actions = Vec::new();
            if p.enabled {
                if !p.manifest.options.is_empty() {
                    actions.push(RowAction::link(
                        "Settings",
                        crate::modules::settings_url(p.id()),
                    ));
                }
                actions.push(RowAction::post("Disable", format!("disable:{}", p.id())));
            } else {
                actions.push(RowAction::post("Enable", format!("enable:{}", p.id())));
            }
            let prefix = format!("{}/", p.rel(""));
            let broken = load_errors
                .iter()
                .any(|e| e.file.starts_with(prefix.trim_end_matches('/')));
            let state = match (p.enabled, broken) {
                (false, _) => "Disabled",
                (true, true) => "Load error",
                (true, false) => "Running",
            };
            let partner = if info.partner_uri.is_empty() {
                Cell::text(info.partner_name.clone())
            } else {
                Cell::link(info.partner_name.clone(), info.partner_uri.clone())
            };
            Row {
                id: p.id().to_owned(),
                cells: vec![
                    Cell::text(info.name.clone()),
                    Cell::text(p.id()),
                    Cell::text(info.version.clone()),
                    Cell::text(info.version_date.clone()),
                    partner,
                    Cell::text(state),
                ],
                actions,
                edit_url: None,
            }
        })
        .collect();
    let view = ListView {
        title: "Installed solutions".into(),
        columns: COLUMNS
            .iter()
            .map(|t| Column {
                title: (*t).into(),
                sort_url: None,
                sorted: None,
            })
            .collect(),
        rows,
        reset_url: crate::urls::page("partner_modules.php"),
        notice: page
            .site
            .project
            .packages
            .is_empty()
            .then(|| "No modules. To install: bystrex module add <package>.".into()),
        errors,
        ..ListView::default()
    };
    page.list(&view).await
}
