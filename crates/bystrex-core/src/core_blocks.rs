//! Core blocks (`{{ block("bx:menu", …) }}`) and their names in Bitrix.
//!
//! A migrated component call keeps the Bitrix name and parameters: synonyms
//! like `bitrix:breadcrumb` lead to the core block, and parameters that make no
//! sense in the core (cache, menu depth, internal ones) are accepted and unused.

use crate::layout::core_component;

/// Core blocks without a namespace.
pub const BLOCKS: &[&str] = &[
    "menu",
    "breadcrumbs",
    "iblock.list",
    "iblock.sections",
    "iblock.filter",
    "search",
    "form",
    "socserv.auth.form",
    "news",
    "news.list",
    "news.detail",
    "search.page",
    "search.title",
    "main.share",
    "main.include",
    "sale.basket.basket",
    "sale.basket.basket.line",
    "sale.order.ajax",
];

/// Bitrix components that have a different name in the core.
const ALIASES: &[(&str, &str)] = &[
    ("breadcrumb", "breadcrumbs"),
    ("search.form", "search"),
    ("form.result.new", "form"),
];

/// Core block by the call name: `bx:menu`, `bitrix:menu`, `menu`,
/// `bitrix:breadcrumb`. `None` means the core has no such block.
pub fn resolve(name: &str) -> Option<&'static str> {
    let bare = core_component(name);
    if bare.contains(':') {
        return None;
    }
    BLOCKS.iter().copied().find(|b| *b == bare).or_else(|| {
        ALIASES
            .iter()
            .find(|(from, _)| *from == bare)
            .map(|(_, to)| *to)
    })
}

/// The block gives the template the Bitrix component's `arResult` and `arParams`: a migrated
/// component template (`template="top"`) works with them. Other blocks render
/// their own data with their own template.
pub fn compat_templates(block: &str) -> bool {
    matches!(
        block,
        "menu"
            | "breadcrumbs"
            | "news"
            | "news.list"
            | "news.detail"
            | "search.page"
            | "search.title"
    )
}

/// Bitrix parameters common to all components: cache, composite, AJAX.
const COMMON_PREFIXES: &[&str] = &["CACHE_", "COMPOSITE_", "AJAX_"];
const COMMON: &[&str] = &["COMPONENT_TEMPLATE"];

/// Bitrix parameters per block: accepted for compatibility.
fn compatible(block: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match block {
        "menu" => (
            &["MENU_CACHE_"],
            &[
                "ROOT_MENU_TYPE",
                "CHILD_MENU_TYPE",
                "MENU_TYPES",
                "MAX_LEVEL",
                "USE_EXT",
                "DELAY",
                "ALLOW_MULTI_SELECT",
                "CACHE_SELECTED_ITEMS",
                "ADD_ADMIN_PANEL_BUTTONS",
                "MENU_THEME",
            ],
        ),
        "breadcrumbs" => (&[], &["START_FROM", "PATH", "SITE_ID"]),
        "form" => (
            &[],
            &[
                "SEF_MODE",
                "SEF_FOLDER",
                "VARIABLE_ALIASES",
                "RESULT_ID",
                "LIST_URL",
                "EDIT_URL",
                "SUCCESS_URL",
                "CHAIN_ITEM_TEXT",
                "CHAIN_ITEM_LINK",
                "IGNORE_CUSTOM_TEMPLATE",
                "USE_EXTENDED_ERRORS",
            ],
        ),
        "main.include" => (&[], &["EDIT_TEMPLATE", "EDIT_MODE"]),
        "search" => (
            &["CATEGORY_", "PRICE_", "PREVIEW_"],
            &[
                "PAGE",
                "USE_SUGGEST",
                "NUM_CATEGORIES",
                "TOP_COUNT",
                "ORDER",
                "USE_LANGUAGE_GUESS",
                "CHECK_DATES",
                "SHOW_OTHERS",
                "OTHERS_CATEGORY_TITLE",
                "SHOW_INPUT",
                "INPUT_ID",
                "CONTAINER_ID",
                "SHOW_PREVIEW",
                "CONVERT_CURRENCY",
            ],
        ),
        _ => (&[], &[]),
    }
}

/// A Bitrix parameter that block `block` (a name from [`resolve`]) accepts and
/// does not use. The block's own parameters are not included here.
pub fn ignored_param(block: &str, key: &str) -> bool {
    if block == "menu" && key == "ROOT_MENU_TYPE" {
        // The menu type is the `name` parameter; see [`param_alias`].
        return false;
    }
    // Basket blocks take their data from the visitor's basket: the dozens of
    // display parameters of the Bitrix components are accepted as they are.
    if block.starts_with("sale.") {
        return is_bitrix_param(key);
    }
    let (prefixes, names) = compatible(block);
    COMMON.contains(&key)
        || names.contains(&key)
        || COMMON_PREFIXES
            .iter()
            .chain(prefixes)
            .any(|p| key.starts_with(p))
}

/// A Bitrix-style parameter name: `PATH_TO_BASKET`, `SHOW_NUM_PRODUCTS`.
fn is_bitrix_param(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_uppercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A Bitrix parameter that has a different name in the block: `ROOT_MENU_TYPE` → `name`.
pub fn param_alias(block: &str, key: &str) -> Option<&'static str> {
    (block == "menu" && key == "ROOT_MENU_TYPE").then_some("name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_params_of_bitrix() {
        assert_eq!(resolve("bitrix:menu"), Some("menu"));
        assert_eq!(resolve("bx:breadcrumbs"), Some("breadcrumbs"));
        assert_eq!(resolve("bitrix:breadcrumb"), Some("breadcrumbs"));
        assert_eq!(resolve("bitrix:search.title"), Some("search.title"));
        assert_eq!(resolve("bitrix:search.form"), Some("search"));
        assert_eq!(resolve("bitrix:main.include"), Some("main.include"));
        assert_eq!(resolve("bitrix:form.result.new"), Some("form"));
        assert_eq!(resolve("bitrix:main.nothing"), None);
        assert_eq!(resolve("acme:menu"), None);
        assert_eq!(resolve("bx:acme:menu"), None);
        assert!(ignored_param("menu", "MENU_CACHE_TYPE"));
        assert!(ignored_param("menu", "MAX_LEVEL"));
        assert!(ignored_param("news.list", "CACHE_TIME"));
        assert!(!ignored_param("menu", "ROOT_MENU_TYPE"));
        assert!(!ignored_param("menu", "name"));
        assert!(!ignored_param("form", "MAX_LEVEL"));
        assert_eq!(param_alias("menu", "ROOT_MENU_TYPE"), Some("name"));
        assert_eq!(
            resolve("bitrix:sale.basket.basket.line"),
            Some("sale.basket.basket.line")
        );
        assert!(ignored_param("sale.basket.basket", "PATH_TO_ORDER"));
        assert!(!ignored_param("sale.basket.basket", "template"));
    }
}
