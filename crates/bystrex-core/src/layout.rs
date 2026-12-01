//! Site project layout: the `local/` folder is organized as in 1C-Bitrix.

/// Site templates: `local/templates/<template>/`.
pub const TEMPLATES: &str = "local/templates";
/// Site code: `local/php_interface/*.js`, the replacement for `init.php`.
pub const PHP_INTERFACE: &str = "local/php_interface";
/// Third-party modules: `local/modules/<vendor>.<module>/`.
pub const MODULES: &str = "local/modules";
/// The site's own components: `local/components/<namespace>/<name>/`.
pub const COMPONENTS: &str = "local/components";
/// Namespace of core components; `bitrix` is accepted as a synonym.
pub const CORE_NAMESPACE: &str = "bx";
/// Default component template.
pub const DEFAULT_COMPONENT_TEMPLATE: &str = ".default";

/// Path of a core component template inside the site template folder:
/// `components/bx/<name>/.default/template.html`.
pub fn component_template(name: &str) -> String {
    format!("components/{CORE_NAMESPACE}/{name}/{DEFAULT_COMPONENT_TEMPLATE}/template.html")
}

/// Folder of a named core component template: `components/bx/<name>/<template>`.
/// The template name is letters, digits, `_`, `-`, `.`; `None` means an invalid name
/// (`..`, `/`, empty), so the path cannot leave the component folder.
pub fn component_folder(name: &str, template: &str) -> Option<String> {
    let template = if template.is_empty() {
        DEFAULT_COMPONENT_TEMPLATE
    } else {
        template
    };
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s != "."
            && !s.starts_with("..")
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    (ok(name) && ok(template)).then(|| format!("components/{CORE_NAMESPACE}/{name}/{template}"))
}

/// Core component name by the path of its template with any valid name:
/// `components/bx/<name>/<template>/template.html`.
pub fn component_of(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("components/")?;
    let rest = rest.strip_prefix(CORE_NAMESPACE)?.strip_prefix('/')?;
    let (name, tail) = rest.split_once('/')?;
    let template = tail.strip_suffix("/template.html")?;
    component_folder(name, template).map(|_| name)
}

/// Core component name without a namespace: `bx:menu` and `bitrix:menu` → `menu`.
pub fn core_component(name: &str) -> &str {
    match name.split_once(':') {
        Some((CORE_NAMESPACE | "bitrix", rest)) => rest,
        _ => name,
    }
}

/// File of an own component in its folder: `local/components/<ns>/<name>/component.js`.
pub const COMPONENT_FILE: &str = "component.js";
/// The `arResult` handler in the component template folder (like `result_modifier.php`).
pub const RESULT_MODIFIER: &str = "result_modifier.js";

/// The site's own component `acme:promo` → (`acme`, `promo`). The namespace is
/// lowercase ASCII letters, digits, `_`; the name also allows `.` and `-`, not leading with a dot.
/// Core namespaces (`bx`, `bitrix`) do not belong to own components.
pub fn own_component(name: &str) -> Option<(&str, &str)> {
    let (ns, local) = name.split_once(':')?;
    let ns_ok = !ns.is_empty()
        && ns.len() <= 32
        && ns
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && ns != CORE_NAMESPACE
        && ns != "bitrix";
    let name_ok = !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    (ns_ok && name_ok).then_some((ns, local))
}

/// Own component folder from the project root: `local/components/acme/promo`.
pub fn own_component_dir(ns: &str, name: &str) -> String {
    format!("{COMPONENTS}/{ns}/{name}")
}

/// Site template folder from the project root: `local/templates/main`.
pub fn template_dir(template: &str) -> String {
    format!("{TEMPLATES}/{template}")
}

/// Template folder address on the site, `SITE_TEMPLATE_PATH`: `/local/templates/main`.
pub fn template_path(template: &str) -> String {
    format!("/{TEMPLATES}/{template}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_folders_stay_inside() {
        assert_eq!(
            component_folder("news.list", "").as_deref(),
            Some("components/bx/news.list/.default")
        );
        assert_eq!(
            component_folder("news.list", "flat").as_deref(),
            Some("components/bx/news.list/flat")
        );
        for bad in ["..", ".", "../x", "a/b", "a\\b", "%2e%2e"] {
            assert_eq!(component_folder("news.list", bad), None, "{bad}");
        }
    }

    #[test]
    fn components() {
        assert_eq!(
            component_template("menu"),
            "components/bx/menu/.default/template.html"
        );
        assert_eq!(
            component_of("components/bx/iblock.list/.default/template.html"),
            Some("iblock.list")
        );
        assert_eq!(
            component_of("components/bx/news.list/flat/template.html"),
            Some("news.list")
        );
        assert_eq!(
            component_of("components/bx/news.list/../template.html"),
            None
        );
        assert_eq!(component_of("news.html"), None);
        assert_eq!(core_component("bx:menu"), "menu");
        assert_eq!(core_component("bitrix:menu"), "menu");
        assert_eq!(core_component("menu"), "menu");
        assert_eq!(core_component("acme:calc"), "acme:calc");
        assert_eq!(template_path("main"), "/local/templates/main");
    }

    #[test]
    fn own_components_cannot_take_core_names_or_paths() {
        assert_eq!(own_component("acme:promo"), Some(("acme", "promo")));
        assert_eq!(
            own_component("acme:catalog.top"),
            Some(("acme", "catalog.top"))
        );
        for bad in [
            "bx:menu",
            "bitrix:news.list",
            "menu",
            "acme:",
            ":promo",
            "acme:..",
            "acme:../x",
            "acme:a/b",
            "Acme:promo",
            "ac/me:promo",
            "acme:.hidden",
            "acme:pro:mo",
        ] {
            assert_eq!(own_component(bad), None, "{bad}");
        }
    }
}
