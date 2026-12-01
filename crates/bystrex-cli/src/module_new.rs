//! `bystrex module new <vendor.module>`: a module skeleton in the Bitrix layout.

use std::path::Path;
use std::process::ExitCode;

use anyhow::bail;
use bystrex_core::layout::MODULES;
use bystrex_core::package::{self, API_VERSION};

use crate::commands::require_project;

fn files(id: &str, name: &str) -> Vec<(&'static str, String)> {
    let prefix = package::code_prefix(id);
    vec![
        (
            "install/module.toml",
            format!(
                r#"[module]
id = "{id}"
name = "{name}"
description = ""
version = "0.1.0"
version_date = ""
partner_name = ""
partner_uri = ""
license = "MIT"
bystrex = ">={API_VERSION}"

# Access to site data: only what is declared here.
[permissions]
iblocks = {{ read = [], write = [] }}

[rights]
levels = [["D", "Access denied"], ["R", "Read"], ["W", "Full access"]]
default = "D"
"#
            ),
        ),
        (
            "include.js",
            format!(
                r#"// Module entry point, like include.php. Subscriptions in the Bitrix style or via bystrex.on.
// AddEventHandler("iblock", "OnBeforeIBlockElementAdd", (arFields) => {{
//   if (!arFields.NAME) {{
//     APPLICATION.ThrowException("No name.");
//     return false;
//   }}
// }});
bystrex.log("module {id} loaded");
"#
            ),
        ),
        (
            "options.toml",
            r#"# Module settings: the /bitrix/admin/settings.php?mid=<id> form.
[[option]]
code = "title"
name = "Title"
default = "Example"
"#
            .to_owned(),
        ),
        (
            "admin/menu.toml",
            format!(
                r#"[[menu]]
parent_menu = "global_menu_services"
sort = 500
text = "{name}"
url = "{prefix}main.php"
"#
            ),
        ),
        (
            "admin/main.js",
            r#"// The /bitrix/admin/<vendor>_<module>_main.php page: return a list or a form.
bystrex.admin.page("main", (request) => ({
  list: {
    title: bystrex.settings.get("title"),
    columns: ["Parameter", "Value"],
    rows: [{ id: 1, cells: ["User", request.user.login] }],
  },
}));
"#
            .to_owned(),
        ),
    ]
}

pub fn new(root: &Path, id: &str, name: Option<&str>) -> anyhow::Result<ExitCode> {
    require_project(root)?;
    if !package::valid_id(id) {
        bail!(
            "module id \"{id}\" — expected vendor.module: lowercase Latin letters, digits, \"_\""
        );
    }
    let dir = root.join(MODULES).join(id);
    if dir.exists() {
        bail!("folder {} already exists", dir.display());
    }
    for (rel, text) in files(id, name.unwrap_or(id)) {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, text)?;
    }
    println!(
        "Module {} created. To check: bystrex check",
        dir.strip_prefix(root).unwrap_or(&dir).display()
    );
    Ok(ExitCode::SUCCESS)
}
