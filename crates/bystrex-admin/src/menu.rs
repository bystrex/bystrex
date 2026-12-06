//! The admin main menu: sections by sort,
//! modules add items, a section without items is hidden (except "Desktop").

use bystrex_db::{groups, iblocks, Db};
use bystrex_web::site::Site;
use serde::Serialize;

use crate::auth::Viewer;
use crate::error::AdminError;
use crate::urls;

#[derive(Debug, Clone, Serialize)]
pub struct Section {
    /// Section for modules' `parent_menu`: `content`, `shop`, ...
    pub key: &'static str,
    pub title: &'static str,
    pub sort: u32,
    /// Short section label in the collapsed menu.
    pub mark: &'static str,
    pub url: Option<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub title: String,
    pub sort: u32,
    pub url: Option<String>,
    pub items: Vec<Item>,
}

impl Item {
    pub(crate) fn link(title: impl Into<String>, sort: u32, url: String) -> Self {
        Self {
            title: title.into(),
            sort,
            url: Some(url),
            items: Vec::new(),
        }
    }

    pub(crate) fn group(title: impl Into<String>, sort: u32, items: Vec<Item>) -> Self {
        Self {
            title: title.into(),
            sort,
            url: None,
            items,
        }
    }
}

/// An infoblock available to the user in the admin.
#[derive(Debug, Clone, Serialize)]
pub struct IblockEntry {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub type_id: String,
    pub letter: char,
}

/// Minimum infoblock permission at which it is visible in the admin: "View in panel".
pub const IBLOCK_PANEL: char = 'S';
/// Permission to change elements.
pub const IBLOCK_WRITE: char = 'W';

/// Infoblocks the user sees in the admin, by type and name.
pub async fn visible_iblocks(
    db: &Db,
    site: &Site,
    viewer: &Viewer,
) -> Result<Vec<IblockEntry>, AdminError> {
    let mut out = Vec::new();
    for row in iblocks::list(db).await? {
        let letter = groups::iblock_letter(db, &viewer.groups, row.id).await?;
        if letter < IBLOCK_PANEL {
            continue;
        }
        let type_id = site
            .project
            .iblock(&row.code)
            .and_then(|s| s.header.type_id.clone())
            .unwrap_or_else(|| row.code.clone());
        out.push(IblockEntry {
            id: row.id,
            code: row.code,
            name: row.name,
            type_id,
            letter,
        });
    }
    out.sort_by(|a, b| (&a.type_id, &a.name).cmp(&(&b.type_id, &b.name)));
    Ok(out)
}

pub async fn build(db: &Db, site: &Site, viewer: &Viewer) -> Result<Vec<Section>, AdminError> {
    let main = groups::module_letter(db, &viewer.groups, "main").await?;

    // Content: an item per infoblock type → infoblocks.
    let types = site.project.all_iblock_types();
    let mut content: Vec<Item> = Vec::new();
    for entry in visible_iblocks(db, site, viewer).await? {
        let link = Item::link(
            entry.name.clone(),
            100,
            urls::element_list(entry.id, &entry.type_id),
        );
        let kind = types.iter().find(|t| t.id == entry.type_id);
        let title = kind.map_or_else(|| entry.type_id.clone(), |t| t.name.clone());
        let sort = kind.map_or(500, |t| t.sort);
        match content.iter_mut().find(|i| i.title == title) {
            Some(group) => group.items.push(link),
            None => content.push(Item::group(title, sort, vec![link])),
        }
    }
    // "Site structure → Files and folders": pages and menus.
    if groups::module_letter(db, &viewer.groups, "fileman").await? >= 'R' {
        content.push(Item::group(
            "Site structure",
            10,
            vec![Item::link(
                "Files and folders",
                100,
                crate::pages::structure_url("/"),
            )],
        ));
        content.push(Item::link(
            "Media library",
            3000,
            crate::pages::medialib_url(),
        ));
    }
    // "Infoblocks → Infoblock types": schema settings.
    let iblock_module = groups::module_letter(db, &viewer.groups, "iblock").await?;
    if iblock_module >= 'R' {
        let mut types_item = Item::link("Infoblock types", 100, crate::pages::types_url());
        types_item.items = types
            .iter()
            .map(|t| Item::link(t.name.clone(), t.sort, crate::pages::iblocks_url(&t.id)))
            .collect();
        content.push(Item::group("Infoblocks", 2000, vec![types_item]));
    }

    // "Reference tables": the equivalent of Highload blocks.
    let (module, links) = crate::pages::reference_urls(site);
    if links.len() > 1 && groups::module_letter(db, &viewer.groups, module).await? >= 'R' {
        let links = links
            .into_iter()
            .enumerate()
            .map(|(n, (title, url))| {
                Item::link(title, 100 + 10 * u32::try_from(n).unwrap_or(0), url)
            })
            .collect();
        content.push(Item::group("Reference tables", 2100, links));
    }

    // Settings.
    let mut settings = Vec::new();
    if main >= 'R' {
        settings.push(Item::group(
            "Users",
            100,
            vec![
                Item::link("User list", 100, urls::page("user_admin.php")),
                Item::link("User groups", 200, urls::page("group_admin.php")),
            ],
        ));
        let mut tools = vec![Item::link("Event log", 700, urls::page("event_log.php"))];
        if main >= groups::FULL_MODULE {
            tools.push(Item::link(
                "Backup",
                500,
                format!("{}?lang=ru", urls::page("dump.php")),
            ));
            tools.push(Item::link(
                "REST API keys",
                650,
                crate::pages::api_keys_url(),
            ));
            tools.push(Item::link("Webhooks", 660, crate::pages::webhooks_url()));
        }
        settings.push(Item::group("Tools", 1800, tools));
    } else {
        settings.push(Item::link(
            "My profile",
            100,
            format!("{}?ID={}", urls::page("user_edit.php"), viewer.user.id),
        ));
    }

    // Proactive protection.
    let security = groups::module_letter(db, &viewer.groups, bystrex_web::security::MODULE).await?;
    if security >= 'T' {
        let links = crate::pages::security_urls(security >= groups::FULL_MODULE)
            .into_iter()
            .zip((1..).map(|n| n * 100))
            .map(|((title, url), sort)| Item::link(title, sort, url))
            .collect();
        settings.push(Item::group("Proactive protection", 210, links));
    }

    // Currencies, when "Catalog" is enabled.
    if site.project.config.modules.catalog {
        let (module, url) = crate::pages::currencies_url();
        if groups::module_letter(db, &viewer.groups, module).await? >= 'R' {
            settings.push(Item::link("Currencies", 300, url));
        }
    }

    // Store → Orders, when "Shop" is enabled.
    let mut shop = Vec::new();
    if site.project.config.modules.shop {
        let (module, url) = crate::pages::orders_url();
        if groups::module_letter(db, &viewer.groups, module).await? >= 'R' {
            shop.push(Item::link("Orders", 100, url));
            let (_, rules) = crate::pages::discounts_url();
            let rules = Item::link("Basket rules", 100, rules);
            shop.push(Item::group("Marketing", 300, vec![rules]));
        }
    }
    // Store → Settings → 1C exchange log, when "Catalog" is enabled.
    if site.project.config.modules.catalog {
        let (module, url) = crate::pages::exchange_log_url();
        if groups::module_letter(db, &viewer.groups, module).await? >= 'R' {
            let log = Item::link("1C exchange log", 100, url);
            shop.push(Item::group("Settings", 900, vec![log]));
        }
    }

    // Third-party modules: settings and the solutions list.
    let mut solutions = Vec::new();
    let mut module_settings = Vec::new();
    for package in site.project.packages.iter().filter(|p| p.enabled) {
        let letter = crate::modules::letter(db, viewer, package).await?;
        if letter >= groups::FULL_MODULE && !package.manifest.options.is_empty() {
            module_settings.push(Item::link(
                package.manifest.module.name.clone(),
                100,
                crate::modules::settings_url(package.id()),
            ));
        }
    }
    if main >= groups::FULL_MODULE {
        module_settings.push(Item::link(
            "Social services",
            50,
            crate::pages::socserv_url(),
        ));
        solutions.push(Item::link(
            "Installed solutions",
            300,
            urls::page("partner_modules.php"),
        ));
    }
    let mut product = Vec::new();
    if main >= 'R' {
        let (site_links, lang_links) = crate::pages::site_urls();
        let group = |links: [(&'static str, String); 2]| -> Vec<Item> {
            links
                .into_iter()
                .zip([100, 200])
                .map(|((title, url), sort)| Item::link(title, sort, url))
                .collect()
        };
        product.push(Item::group("Sites", 100, group(site_links)));
        product.push(Item::group("Language settings", 200, group(lang_links)));
        let mail = crate::pages::mail_urls()
            .into_iter()
            .zip([100, 200, 300])
            .map(|((title, url), sort)| Item::link(title, sort, url))
            .collect();
        product.push(Item::group("Mail and SMS events", 300, mail));
    }
    if !module_settings.is_empty() {
        product.push(Item::group("Module settings", 500, module_settings));
    }
    if !product.is_empty() {
        settings.push(Item::group("Product settings", 1700, product));
    }

    // Services → Web forms.
    let mut services = Vec::new();
    if groups::module_letter(db, &viewer.groups, "form").await? >= 'R' {
        let links = crate::pages::form_urls(site)
            .into_iter()
            .enumerate()
            .map(|(n, (title, url))| {
                Item::link(title, 100 + 10 * u32::try_from(n).unwrap_or(0), url)
            })
            .collect();
        services.push(Item::group("Web forms", 100, links));
    }

    let section = |key, title, sort, mark, items| Section {
        key,
        title,
        sort,
        mark,
        url: None,
        items,
    };
    let mut sections = vec![
        Section {
            url: Some(urls::page("")),
            ..section("desktop", "Desktop", 50, "D", Vec::new())
        },
        section("content", "Content", 100, "C", content),
        section("sites", "Sites", 130, "W", Vec::new()),
        section("marketing", "Marketing", 150, "M", Vec::new()),
        section("shop", "Shop", 200, "S", shop),
        section("services", "Services", 300, "V", services),
        section("analytics", "Analytics", 400, "A", Vec::new()),
        section("marketplace", "Marketplace", 450, "P", solutions),
        section("settings", "Settings", 500, "G", settings),
    ];
    for (key, item) in crate::modules::menu_items(db, site, viewer).await? {
        if let Some(target) = sections.iter_mut().find(|s| s.key == key) {
            target.items.push(item);
        }
    }
    let mut sections: Vec<Section> = sections
        .into_iter()
        .filter(|s| s.sort == 50 || !s.items.is_empty())
        .collect();
    sections.sort_by_key(|s| s.sort);
    for section in &mut sections {
        sort_items(&mut section.items);
    }
    Ok(sections)
}

fn sort_items(items: &mut [Item]) {
    items.sort_by_key(|i| i.sort);
    for item in items {
        sort_items(&mut item.items);
    }
}
