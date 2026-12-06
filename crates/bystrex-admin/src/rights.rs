//! Modules with letter permissions: rows of a group's "Access" tab.
//! The core provides its modules; enabled modules and plugin packages add their own.

use bystrex_web::site::Site;

/// A module and its access levels: letter → label, ascending.
#[derive(Debug, Clone)]
pub struct ModuleRights {
    pub code: String,
    pub title: String,
    pub levels: Vec<(String, String)>,
}

fn module(code: &str, title: &str, levels: &[(&str, &str)]) -> ModuleRights {
    ModuleRights {
        code: code.into(),
        title: title.into(),
        levels: levels
            .iter()
            .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
            .collect(),
    }
}

/// Site modules with permissions, in the order of the "Access" tab rows.
pub fn modules(site: &Site) -> Vec<ModuleRights> {
    let mut out = vec![
        module(
            "main",
            "Main module",
            &[
                ("D", "Access denied"),
                ("P", "Edit own profile"),
                ("R", "View all module data"),
                ("T", "View and edit own profile"),
                ("V", "View data and edit specified profiles"),
                ("W", "Full access"),
            ],
        ),
        module(
            "iblock",
            "Information blocks",
            &[("D", "Access denied"), ("R", "Read"), ("W", "Full access")],
        ),
        module(
            "fileman",
            "Structure management",
            &[
                ("D", "Access denied"),
                ("R", "View files and menus"),
                ("W", "Full access"),
            ],
        ),
        module(
            "form",
            "Web forms",
            &[
                ("D", "Access denied"),
                ("R", "View forms and results"),
                ("W", "Full access"),
            ],
        ),
        module(
            "highloadblock",
            "Reference tables (Highload blocks)",
            &[
                ("D", "Access denied"),
                ("R", "View records"),
                ("W", "Full access"),
            ],
        ),
        module(
            "security",
            "Proactive protection",
            &[
                ("D", "Access denied"),
                ("F", "Bypass the proactive filter"),
                ("T", "View all data"),
                ("W", "Full access"),
            ],
        ),
    ];
    if site.project.config.modules.catalog {
        out.push(module(
            "catalog",
            "Commercial catalog",
            &[
                ("D", "Access denied"),
                ("R", "View"),
                ("W", "Full access, including the 1C exchange"),
            ],
        ));
        if site.project.config.modules.shop {
            out.push(module(
                "sale",
                "Online store",
                &[
                    ("D", "Access denied"),
                    ("R", "View orders"),
                    ("U", "Process orders"),
                    ("W", "Full access"),
                ],
            ));
        }
        out.push(module(
            "currency",
            "Currencies",
            &[
                ("D", "Access denied"),
                ("R", "View currencies and rates"),
                ("W", "Full access"),
            ],
        ));
    }
    // Third-party modules: levels from `[rights]` or "denied / read / full".
    for package in site.project.packages.iter().filter(|p| p.enabled) {
        let levels = match &package.manifest.rights {
            Some(rights) => rights.levels.clone(),
            None => [("D", "Access denied"), ("R", "Read"), ("W", "Full access")]
                .iter()
                .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
                .collect(),
        };
        out.push(ModuleRights {
            code: package.id().to_owned(),
            title: package.manifest.module.name.clone(),
            levels,
        });
    }
    out
}
