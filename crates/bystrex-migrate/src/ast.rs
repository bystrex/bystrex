//! Template PHP tree: the statements and expressions found
//! in component `template.php` files.

/// Part of a string with interpolations.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Lit(String),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Var(String),
    /// `$a[k]`; `None` — `$a[]`.
    Index(Box<Expr>, Option<Box<Expr>>),
    Prop(Box<Expr>, String),
    Str(String),
    Interp(Vec<Part>),
    Num(String),
    /// A constant or `true`/`false`/`null` (lowercase).
    Const(String),
    Call(String, Vec<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    /// `Class::method(...)`.
    Static(String, String, Vec<Expr>),
    /// `Class::CONST`.
    ClassConst(String, String),
    Array(Vec<(Option<Expr>, Expr)>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `c ? t : f`; `None` — `c ?: f`.
    Ternary(Box<Expr>, Option<Box<Expr>>, Box<Expr>),
    Isset(Vec<Expr>),
    Empty(Box<Expr>),
    Assign(Box<Expr>, &'static str, Box<Expr>),
    Cast(String, Box<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Html(String),
    Echo(Vec<Expr>),
    /// `if`/`elseif` branches and `else`.
    If(Vec<(Expr, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Foreach {
        subject: Expr,
        key: Option<String>,
        value: String,
        body: Vec<Stmt>,
    },
    /// `for ($i = start; $i < end; $i++)`; `inclusive` means a `<=` comparison.
    For {
        var: String,
        start: Expr,
        end: Expr,
        inclusive: bool,
        body: Vec<Stmt>,
    },
    Expr(Expr),
    /// `break;` or `continue;` without a level.
    Jump(&'static str),
    /// `return;` means the template outputs nothing further; `return $var;`
    /// means the template output is collected in the variable `var`.
    Return(Option<String>),
    /// A service statement with no output: `use`, `global`.
    Skip,
    /// A construct the converter does not translate.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: Kind,
    pub line: usize,
    /// Original statement text, for the `MIGRATE:` mark.
    pub src: String,
}
