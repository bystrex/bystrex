//! A public Bitrix page (`/about/index.php`) → page body
//! `pages/…html`. The site template header and footer includes are removed (the
//! `layout` plays their role), the title and description go to front matter, and
//! component calls become block calls with the same parameters, so the
//! "Block parameters" dialog shows the previous values after migration.

use crate::ast::{Expr, Kind, Stmt};
use crate::emit::{Emitter, Note};
use crate::lex::LexError;

/// Core files of the previous system that a page includes around its content.
const FRAME: &[&str] = &[
    "/bitrix/header.php",
    "/bitrix/footer.php",
    "/bitrix/modules/main/include/prolog_before.php",
    "/bitrix/modules/main/include/prolog_after.php",
    "/bitrix/modules/main/include/epilog_before.php",
    "/bitrix/modules/main/include/epilog_after.php",
];

/// A migrated page.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// `$APPLICATION->SetTitle("…")` or the page property `title`.
    pub title: Option<String>,
    /// Page property `description`.
    pub description: Option<String>,
    /// Window title: the page property `title`, in any order relative to
    /// `SetTitle`. Core front matter has a single `title`: a different window
    /// title stays a mark, and migration to other platforms takes it from here.
    pub window_title: Option<String>,
    /// Other page properties with lowercase names: `keywords`, `robots`, custom ones.
    pub properties: std::collections::BTreeMap<String, String>,
    /// Page body: a Jinja template.
    pub jinja: String,
    pub notes: Vec<Note>,
}

/// `require($_SERVER["DOCUMENT_ROOT"]."/bitrix/header.php")` and the like.
fn is_frame(stmt: &Stmt) -> bool {
    if !matches!(stmt.kind, Kind::Unknown) {
        return false;
    }
    let src = stmt.src.trim().to_ascii_lowercase();
    let Some(rest) = ["require_once", "include_once", "require", "include"]
        .iter()
        .find_map(|kw| src.strip_prefix(kw))
    else {
        return false;
    };
    // The path is the statement's last string literal, from the site root.
    let quoted: Vec<&str> = rest.split(['"', '\'']).collect();
    let path = quoted.len().checked_sub(2).and_then(|i| quoted.get(i));
    rest.contains("$_server[") && path.is_some_and(|p| FRAME.contains(p))
}

/// A string literal as is, without interpolations.
fn literal(e: Option<&Expr>) -> Option<&str> {
    match e {
        Some(Expr::Str(s)) => Some(s),
        _ => None,
    }
}

/// A `$APPLICATION` method call that sets a page property: moves it into `page`.
fn property(page: &mut Page, stmt: &Stmt, notes: &mut Vec<Note>) -> bool {
    let Kind::Expr(Expr::Method(obj, method, args)) = &stmt.kind else {
        return false;
    };
    if !matches!(&**obj, Expr::Var(v) if v == "APPLICATION") {
        return false;
    }
    let mut note = |text: String| {
        notes.push(Note {
            line: stmt.line,
            text,
        })
    };
    match method.to_ascii_lowercase().as_str() {
        "settitle" => match literal(args.first()) {
            Some(title) => page.title = Some(title.to_owned()),
            None => return false,
        },
        "setpageproperty" => {
            let (Some(key), Some(value)) = (literal(args.first()), literal(args.get(1))) else {
                return false;
            };
            match key.to_ascii_lowercase().as_str() {
                "description" => page.description = Some(value.to_owned()),
                "title" if page.title.is_none() => {
                    page.title = Some(value.to_owned());
                    page.window_title = Some(value.to_owned());
                }
                "title" => {
                    page.window_title = Some(value.to_owned());
                    note(format!(
                        "the window title “{value}” differs from the page title: front matter has one title"
                    ));
                }
                other => match bystrex_core::page_dirs::property_name(other) {
                    Some(name) => {
                        page.properties
                            .insert(name, value.replace(['\r', '\n'], " "));
                    }
                    None => note(format!("page property {other:?}: the name is not moved")),
                },
            }
        }
        _ => return false,
    }
    true
}

/// Translates the page text.
pub fn page(src: &str) -> Result<Page, LexError> {
    let tree = crate::parse::parse(src)?;
    let mut page = Page::default();
    let mut notes = Vec::new();
    let mut body: Vec<Stmt> = Vec::new();
    for stmt in tree {
        if is_frame(&stmt) || property(&mut page, &stmt, &mut notes) {
            continue;
        }
        body.push(stmt);
    }
    let mut emitter = Emitter::new();
    emitter.block(&body);
    let (jinja, more) = emitter.finish();
    notes.extend(more);
    notes.sort_by_key(|n| n.line);
    // Newlines around the removed header and footer are not needed in the body.
    page.jinja = format!("{}\n", jinja.trim());
    page.notes = notes;
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::page;

    #[test]
    fn window_title_kept_in_any_order() {
        let both = "<?$APPLICATION->SetTitle(\"News\");\
                    $APPLICATION->SetPageProperty(\"title\", \"Company news\");?>";
        let done = page(both).unwrap();
        assert_eq!(done.title.as_deref(), Some("News"));
        assert_eq!(done.window_title.as_deref(), Some("Company news"));
        assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
        let reversed = "<?$APPLICATION->SetPageProperty(\"title\", \"Company news\");\
                        $APPLICATION->SetTitle(\"News\");?>";
        let done = page(reversed).unwrap();
        assert_eq!(done.title.as_deref(), Some("News"));
        assert_eq!(done.window_title.as_deref(), Some("Company news"));
    }

    #[test]
    fn header_footer_and_title_leave_the_body() {
        let done = page(
            "<?\nrequire($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/header.php\");\n\
             $APPLICATION->SetTitle(\"News\");\n\
             $APPLICATION->SetPageProperty(\"description\", \"All news\");\n?>\
             <p>Text</p>\n\
             <?$APPLICATION->IncludeComponent(\n\t\"bitrix:news.list\",\n\t\"\",\n\tArray(\n\
             \t\t\"IBLOCK_ID\" => \"1\",\n\t\t\"NEWS_COUNT\" => \"20\",\n\
             \t\t\"FIELD_CODE\" => Array(\"\", \"\"),\n\t\t\"SET_TITLE\" => \"Y\"\n\t),\nfalse\n);?>\n\
             <?require($_SERVER[\"DOCUMENT_ROOT\"].\"/bitrix/footer.php\");?>",
        )
        .unwrap();
        assert!(done.notes.is_empty(), "{:?}", done.notes);
        assert_eq!(done.title.as_deref(), Some("News"));
        assert_eq!(done.description.as_deref(), Some("All news"));
        assert_eq!(
            done.jinja,
            "<p>Text</p>\n{{ block(\"bx:news.list\", IBLOCK_ID=\"1\", NEWS_COUNT=\"20\", \
             FIELD_CODE=[\"\", \"\"], SET_TITLE=\"Y\") }}\n"
        );
    }

    #[test]
    fn request_values_become_query_parameters() {
        let done = page(
            "<?$APPLICATION->IncludeComponent(\"bitrix:news.detail\", \"flat\", array(\
             \"ELEMENT_ID\" => $_REQUEST[\"ID\"], \"ELEMENT_CODE\" => $_GET[\"CODE\"]));?>",
        )
        .unwrap();
        assert!(done.notes.is_empty(), "{:?}", done.notes);
        assert_eq!(
            done.jinja,
            "{{ block(\"bx:news.detail\", template=\"flat\", \
             ELEMENT_ID=request.get.ID|default(\"\"), ELEMENT_CODE=request.get.CODE|default(\"\")) }}\n"
        );
    }

    #[test]
    fn other_includes_and_code_stay_marked() {
        let done = page(
            "<?require($_SERVER[\"DOCUMENT_ROOT\"].\"/local/php_interface/x.php\");\
             require(\"/bitrix/header.php\");\
             $APPLICATION->SetTitle($title);\
             $APPLICATION->SetPageProperty(\"keywords\", \"a, b\");?>{{ x }}",
        )
        .unwrap();
        assert_eq!(done.title, None);
        let texts: Vec<_> = done.notes.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
        // A page property goes to front matter, not to the marks.
        assert_eq!(
            done.properties.get("keywords").map(String::as_str),
            Some("a, b")
        );
        // Page text does not become template tags.
        assert!(
            done.jinja.ends_with("{{ \"{\" }}{ x }}\n"),
            "{}",
            done.jinja
        );
    }
}
