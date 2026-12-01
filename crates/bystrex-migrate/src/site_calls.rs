//! Site template calls (`header.php`, `footer.php`) → Jinja: title,
//! `<head>`, panel, breadcrumbs, page properties, style and script includes.
//! What is not translated is `Unsupported`,
//! and the place stays a MIGRATE mark.

use crate::ast::Expr;
use crate::value::{bare, no, Scope, R};

/// Page properties that `seo` has.
fn seo_property(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "title" => Some("seo.title"),
        "description" => Some("seo.description"),
        "robots" => Some("seo.robots"),
        "keywords" => Some("seo.keywords"),
        _ => None,
    }
}

/// A page property (`page_props`) or folder property (`dir_props`) by string name:
/// the page's `title`, `description`, `robots`, `keywords` come from `seo`; the second
/// argument is the value used when the property is missing.
pub fn property(scope: &Scope, map: &str, args: &[Expr]) -> R {
    let (name, default) = match args {
        [Expr::Str(name)] => (name, None),
        [Expr::Str(name), default] => (name, Some(default)),
        _ => return no("a property not by a string name"),
    };
    let seo = (map == "page_props").then(|| seo_property(name)).flatten();
    let value = match (seo, bystrex_core::page_dirs::property_name(name)) {
        (Some(key), _) => key.to_owned(),
        (None, Some(key)) => format!("{map}[{}]", crate::value::lit(&key)),
        (None, None) => return no(format!("property {name:?}: the name is not migrated")),
    };
    Ok(match default {
        Some(Expr::Const(c)) if c.eq_ignore_ascii_case("false") => value,
        Some(d) => format!("({value}|default({}))", scope.value(d)?),
        None => value,
    })
}

fn literal(e: Option<&Expr>) -> Option<&str> {
    match e {
        Some(Expr::Str(s)) => Some(s),
        _ => None,
    }
}

/// `<meta name>` from a `seo` property, if it is set.
fn meta(name: &str, key: &str) -> String {
    format!("{{% if {key} %}}<meta name=\"{name}\" content=\"{{{{ {key} }}}}\">{{% endif %}}")
}

/// What `ShowHead()` outputs: charset, page meta, the canonical link and the site
/// template styles (`css` are the files present in its folder).
pub fn head(css: &[String]) -> String {
    let mut out = String::from("<meta charset=\"utf-8\">\n");
    out.push_str(&meta("description", "seo.description"));
    out.push('\n');
    out.push_str(&meta("robots", "seo.robots"));
    out.push('\n');
    out.push_str(&meta("keywords", "seo.keywords"));
    out.push('\n');
    out.push_str(
        "{% if seo.canonical %}<link rel=\"canonical\" href=\"{{ seo.canonical }}\">{% endif %}",
    );
    for file in css {
        out.push_str(&format!(
            "\n<link rel=\"stylesheet\" href=\"{{{{ SITE_TEMPLATE_PATH }}}}/{file}\">"
        ));
    }
    out
}

/// `$APPLICATION->Method(…)` as a statement: what it outputs into the template.
pub fn application(scope: &Scope, method: &str, args: &[Expr], css: &[String]) -> R {
    Ok(match method.to_ascii_lowercase().as_str() {
        // Window title; `ShowTitle(false)` is the page title for `<h1>`.
        "showtitle" => match args.first() {
            Some(Expr::Const(c)) if c.eq_ignore_ascii_case("false") => "{{ seo.h1 }}".into(),
            None => "{{ seo.title }}".into(),
            Some(e) => match literal(Some(e)).and_then(seo_property) {
                Some(key) => format!("{{{{ {key} }}}}"),
                None => return no("ShowTitle with its own property"),
            },
        },
        "showhead" => head(css),
        // Public pages have no admin panel: editing is done in edit mode.
        "showpanel" => String::new(),
        // Bystrex adds styles and scripts of component templates to `<head>` itself.
        "showcss" | "showheadstrings" | "showheadscripts" | "showbodyscripts" => String::new(),
        "shownavchain" => "{{ block(\"bx:breadcrumbs\") }}".into(),
        "showproperty" => format!("{{{{ {} }}}}", property(scope, "page_props", args)?),
        "showmeta" => match literal(args.first()) {
            Some(name)
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "description" | "robots" | "keywords"
                ) =>
            {
                let name = name.to_ascii_lowercase();
                meta(&name, &format!("seo.{name}"))
            }
            _ => return no("a meta tag that is not in seo"),
        },
        "includefile" => include_file(scope, args)?,
        // Deferred output: the marker is here, the content comes from component templates.
        "showviewcontent" => {
            let (name, _) = crate::emit::view_args(args.get(..1).unwrap_or(args))?;
            format!("{{{{ bx_view_show({name}) }}}}")
        }
        // A breadcrumb item; the site checks that the link has no `javascript:`.
        "addchainitem" => match args {
            [title, rest @ ..] if rest.len() <= 2 => {
                let mut out = vec![scope.value(title)?];
                if let Some(link) = rest.first() {
                    out.push(scope.value(link)?);
                }
                match rest.get(1) {
                    Some(Expr::Const(c)) if c.eq_ignore_ascii_case("false") => {
                        if out.len() == 1 {
                            out.push("\"\"".into());
                        }
                        out.push("false".into());
                    }
                    Some(Expr::Const(c)) if c.eq_ignore_ascii_case("true") => {}
                    Some(_) => return no("AddChainItem: the third argument is not true/false"),
                    None => {}
                }
                format!("{{{{ bx_chain_add({}) }}}}", out.join(", "))
            }
            _ => return no("AddChainItem without a title"),
        },
        "addviewcontent" => match args {
            [name, value, pos @ ..] => {
                let mut head = vec![name.clone()];
                head.extend(pos.iter().cloned());
                let (name, pos) = crate::emit::view_args(&head)?;
                let html = scope.value(value)?;
                let html = if scope.trusted(value) {
                    format!("({html})|safe")
                } else {
                    html
                };
                format!("{{{{ bx_view_add({name}, {html}{pos}) }}}}")
            }
            _ => return no("AddViewContent without content"),
        },
        "setadditionalcss" => link(scope, args)?,
        "addheadscript" => script(scope, args)?,
        _ => return no(format!("$APPLICATION->{method}()")),
    })
}

/// `IncludeFile(path, params, edit settings)` → an include area.
/// A path not from the root is relative to the site template folder. The edit
/// settings (`MODE`, `NAME`) are not needed: the area is edited with its own editor.
fn include_file(scope: &Scope, args: &[Expr]) -> R {
    match args.get(1) {
        None => {}
        Some(Expr::Array(items)) if items.is_empty() => {}
        Some(_) => return no("IncludeFile with parameters for the file"),
    }
    let path = match args.first() {
        Some(Expr::Str(s)) if !s.starts_with('/') => {
            format!(
                "SITE_TEMPLATE_PATH ~ \"/\" ~ {}",
                scope.value(&Expr::Str(s.clone()))?
            )
        }
        Some(e) => bare(scope.value(e)?),
        None => return no("IncludeFile without a path"),
    };
    Ok(format!(
        "{{{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH={path}) }}}}"
    ))
}

/// `Asset::getInstance()` at the start of a call chain.
pub fn is_asset(obj: &Expr) -> bool {
    matches!(obj, Expr::Static(class, m, _)
        if class.trim_start_matches('\\').rsplit('\\').next() == Some("Asset")
            && m.eq_ignore_ascii_case("getInstance"))
}

/// `Asset::getInstance()->addCss/addJs/addString(…)`.
pub fn asset(scope: &Scope, method: &str, args: &[Expr]) -> R {
    match method.to_ascii_lowercase().as_str() {
        "addcss" => link(scope, args),
        "addjs" => script(scope, args),
        "addstring" => match literal(args.first()) {
            Some(s) => Ok(crate::emit::text(s)),
            None => no("addString is not a literal"),
        },
        _ => no(format!("Asset->{method}()")),
    }
}

fn url(scope: &Scope, args: &[Expr]) -> R {
    match args.first() {
        Some(e) => Ok(bare(scope.value(e)?)),
        None => no("the address is not set"),
    }
}

fn link(scope: &Scope, args: &[Expr]) -> R {
    Ok(format!(
        "<link rel=\"stylesheet\" href=\"{{{{ {} }}}}\">",
        url(scope, args)?
    ))
}

fn script(scope: &Scope, args: &[Expr]) -> R {
    Ok(format!(
        "<script src=\"{{{{ {} }}}}\"></script>",
        url(scope, args)?
    ))
}
