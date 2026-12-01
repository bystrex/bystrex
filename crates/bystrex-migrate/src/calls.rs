//! Calls of functions, static methods and template object methods, and
//! trust in output: which values the previous system has already escaped.

use crate::ast::Expr;
use crate::value::{bare, Origin, Scope, Unsupported, R};

/// `GetCurPage(true)`: a folder gets `index.php` appended, `/` → `/index.php`.
const CUR_PAGE: &str =
    "(request.path ~ \"index.php\" if request.path[-1:] == \"/\" else request.path)";

fn no<T>(what: impl Into<String>) -> Result<T, Unsupported> {
    Err(Unsupported(what.into()))
}

/// `X["ID"]` → `X`: the record the edit area belongs to.
pub fn record_of(id: &Expr) -> Option<&Expr> {
    match id {
        Expr::Index(base, Some(key)) if matches!(&**key, Expr::Str(k) if k == "ID") => Some(base),
        _ => None,
    }
}

impl Scope {
    /// `GetMessage(code, array("#K#" => v))` → `t(code, K=v)`.
    fn message(&self, args: &[Expr]) -> R {
        let Some(code) = args.first() else {
            return no("a phrase without a code");
        };
        let mut out = vec![bare(self.value(code)?)];
        match args.get(1) {
            None => {}
            Some(Expr::Array(items)) => {
                for (key, v) in items {
                    let Some(Expr::Str(k)) = key else {
                        return no("a phrase substitution without a key");
                    };
                    let k = k.trim_matches('#');
                    if !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || k.is_empty() {
                        return no(format!("phrase substitution #{k}#"));
                    }
                    // A phrase escapes the interpolation unless it is marked safe.
                    let value = bare(self.value(v)?);
                    out.push(
                        if self.trusted(v) && !matches!(v, Expr::Str(_) | Expr::Num(_)) {
                            if value.contains(' ') {
                                format!("{k}=({value})|safe")
                            } else {
                                format!("{k}={value}|safe")
                            }
                        } else {
                            format!("{k}={value}")
                        },
                    );
                }
            }
            Some(_) => return no("phrase substitutions not as an array literal"),
        }
        Ok(format!("t({})", out.join(", ")))
    }

    /// `(format, MakeTimeStamp(date[, site format]))` → `(date|bx_date(format))`.
    fn date(&self, args: &[Expr]) -> R {
        match args {
            [format, Expr::Call(f, stamp)] if f.eq_ignore_ascii_case("MakeTimeStamp") => {
                match stamp.first() {
                    Some(value) => Ok(format!(
                        "({}|bx_date({}))",
                        self.value(value)?,
                        bare(self.value(format)?)
                    )),
                    None => no("MakeTimeStamp without a date"),
                }
            }
            _ => no("the date is not from MakeTimeStamp()"),
        }
    }

    pub fn call(&self, f: &str, args: &[Expr]) -> R {
        if f.eq_ignore_ascii_case("date") && matches!(args, [Expr::Str(y)] if y == "Y") {
            return Ok("bx_year()".to_owned());
        }
        let lower = f.to_ascii_lowercase();
        let one = || -> R {
            match args {
                [x] => self.value(x),
                _ => no(format!("{f}: one argument expected")),
            }
        };
        let filter = |name: &str| -> R { Ok(format!("({}|{name})", one()?)) };
        match lower.as_str() {
            "getmessage" => self.message(args),
            "count" | "sizeof" | "strlen" | "mb_strlen" => filter("length"),
            "intval" => filter("int"),
            "floatval" | "doubleval" => filter("float"),
            "strval" => filter("bx_str"),
            "trim" => filter("trim"),
            "strtolower" | "mb_strtolower" | "tolower" => filter("lower"),
            "strtoupper" | "mb_strtoupper" | "toupper" => filter("upper"),
            "htmlspecialcharsbx" | "htmlspecialchars" | "htmlspecialcharsex" => filter("escape"),
            "urlencode" => filter("bx_urlencode"),
            "rawurlencode" => filter("bx_urlencode(true)"),
            // `FormatDate(format, MakeTimeStamp(date))`.
            "formatdate" => self.date(args),
            "is_array" => Ok(format!("({} is bx_array)", one()?)),
            "is_string" => Ok(format!("({} is string)", one()?)),
            "array_key_exists" | "key_exists" => match args {
                [k, a] => Ok(format!("({} in {})", self.value(k)?, self.value(a)?)),
                _ => no("array_key_exists: two arguments"),
            },
            "in_array" => match args {
                [n, h @ Expr::Array(_), ..] => {
                    Ok(format!("({} in {})", self.value(n)?, self.value(h)?))
                }
                _ => no("in_array not over an array literal"),
            },
            "implode" | "join" => match args {
                [sep @ Expr::Str(_), a] | [a, sep @ Expr::Str(_)] => {
                    Ok(format!("({}|join({}))", self.value(a)?, self.value(sep)?))
                }
                _ => no("implode without a separator string"),
            },
            "str_replace" => match args {
                [a @ Expr::Str(_), b @ Expr::Str(_), s] => Ok(format!(
                    "({}|replace({}, {}))",
                    self.value(s)?,
                    self.value(a)?,
                    self.value(b)?
                )),
                _ => no("str_replace not with strings"),
            },
            _ => no(format!("function {f}()")),
        }
    }

    pub fn static_call(&self, class: &str, m: &str, args: &[Expr]) -> R {
        let class = class.rsplit('\\').next().unwrap_or(class);
        match (class, m.to_ascii_lowercase().as_str()) {
            ("Loc", "getmessage") => self.message(args),
            ("CUtil", "jsescape") => match args {
                [x] => Ok(format!("({}|bx_js)", self.value(x)?)),
                _ => no("CUtil::JSEscape: one argument expected"),
            },
            ("CIBlockFormatProperties", "dateformat") => self.date(args),
            // `str_starts_with(GetCurPage(true), $dir)`, as in Bitrix.
            ("CSite", "indir") => match args {
                [Expr::Str(dir)] => Ok(format!(
                    "({}[:{}] == {})",
                    CUR_PAGE,
                    dir.chars().count(),
                    crate::value::lit(dir)
                )),
                _ => no("CSite::InDir not with a string"),
            },
            // The site name is the only core setting available in the template.
            ("COption", "getoptionstring") | ("Option", "get") => match args {
                [Expr::Str(module), Expr::Str(name), ..]
                    if module == "main" && name == "site_name" =>
                {
                    Ok("site.name".to_owned())
                }
                _ => no(format!("module setting {class}::{m}()")),
            },
            _ => no(format!("{class}::{m}()")),
        }
    }

    pub fn method(&self, obj: &Expr, m: &str, args: &[Expr]) -> R {
        let Expr::Var(var) = obj else {
            return no(format!("method ->{m}()"));
        };
        match (var.as_str(), m.to_ascii_lowercase().as_str(), args) {
            ("this", "geteditareaid", [id]) => match record_of(id) {
                Some(record) => Ok(format!("edit_area_id({})", self.path(record)?)),
                None => no("GetEditAreaId not from the record's [\"ID\"]"),
            },
            ("this", "getfolder", []) => Ok("templateFolder".to_owned()),
            // `GetCurPage(false)` is the address without `index.php`; without an
            // argument or with `true` a folder gets `index.php`: `/` → `/index.php`.
            ("APPLICATION", "getcurpage", [Expr::Const(c)]) if c == "false" => {
                Ok("request.path".to_owned())
            }
            ("APPLICATION", "getcurpage", [] | [Expr::Const(_)]) => Ok(CUR_PAGE.to_owned()),
            ("APPLICATION", "gettitle", []) => Ok("seo.h1".to_owned()),
            ("APPLICATION", "getpageproperty" | "getproperty", _) => {
                crate::site_calls::property(self, "page_props", args)
            }
            ("APPLICATION", "getdirproperty", _) => {
                crate::site_calls::property(self, "dir_props", args)
            }
            _ => no(format!("${var}->{m}()")),
        }
    }

    /// The value is already escaped or safe: it is output through `|safe`.
    /// `arResult` keys without `~` and first-level `arParams` keys (and the strings
    /// of their arrays) come escaped from the previous system; `~` keys, deeper
    /// `arParams` values and everything else are escaped by Jinja.
    pub fn trusted(&self, e: &Expr) -> bool {
        if let Some(depth) = self.params_depth(e) {
            return (1..=2).contains(&depth);
        }
        match e {
            Expr::Str(_) | Expr::Num(_) => true,
            Expr::Var(v) => self.vars.get(v) == Some(&Origin::Result),
            Expr::Index(base, Some(key)) => {
                let key_ok = match &**key {
                    Expr::Str(k) => !k.starts_with('~'),
                    Expr::Num(_) => true,
                    _ => false,
                };
                key_ok && self.trusted(base)
            }
            Expr::Ternary(_, Some(t), f) => self.trusted(t) && self.trusted(f),
            Expr::Call(f, args) => match f.to_ascii_lowercase().as_str() {
                "implode" | "join" => args.iter().all(|a| self.trusted(a)),
                // Only `[A-Za-z0-9%+._~-]`.
                "urlencode" | "rawurlencode" => true,
                _ => false,
            },
            // `bx_js` escapes for both JS and HTML: `<>&"'` as `\uXXXX`.
            Expr::Static(c, m, _) => {
                c.rsplit('\\').next() == Some("CUtil") && m.eq_ignore_ascii_case("JSEscape")
            }
            _ => false,
        }
    }

    /// Path depth from `arParams` over keys without `~`; `None` means the path is not from there.
    fn params_depth(&self, e: &Expr) -> Option<usize> {
        match e {
            Expr::Var(v) => match self.vars.get(v) {
                Some(Origin::Params(depth)) => Some(*depth),
                _ => None,
            },
            Expr::Index(base, Some(key)) => match &**key {
                Expr::Str(k) if !k.starts_with('~') => self.params_depth(base).map(|d| d + 1),
                Expr::Num(_) => self.params_depth(base).map(|d| d + 1),
                _ => None,
            },
            _ => None,
        }
    }

    /// Origin of the variable assigned `e` (`element` means an element
    /// of iterating over `e`).
    pub fn origin(&self, e: &Expr, element: bool) -> Origin {
        if let Some(depth) = self.params_depth(e) {
            Origin::Params(depth + usize::from(element))
        } else if self.trusted(e) {
            Origin::Result
        } else {
            Origin::Other
        }
    }

    /// The value is already marked safe by the Jinja function itself: phrases, `|escape`.
    pub fn self_safe(e: &Expr) -> bool {
        match e {
            Expr::Call(f, _) => matches!(
                f.to_ascii_lowercase().as_str(),
                "getmessage" | "htmlspecialcharsbx" | "htmlspecialchars" | "htmlspecialcharsex"
            ),
            Expr::Static(c, m, _) => c.ends_with("Loc") && m.eq_ignore_ascii_case("getmessage"),
            _ => false,
        }
    }
}

/// A literal for a hint in the report.
pub fn short(src: &str) -> String {
    let line = src.lines().next().unwrap_or_default().trim();
    let mut out: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        out.push('…');
    }
    out
}
