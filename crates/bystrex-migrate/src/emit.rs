//! `template.php` tree → Jinja template. What cannot be translated is marked
//! `{# MIGRATE: … #}` and goes into the notes for `MIGRATION.md`.

use crate::ast::{Expr, Kind, Part, Stmt};
use crate::calls::{record_of, short};
use crate::value::{bare, lit, Origin, Scope, Unsupported};

mod component;
mod flow;
use flow::{early_return, is_guard, sink_of};
mod view;
pub(crate) use view::view_args;

/// A note about an untranslated place.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub line: usize,
    pub text: String,
}

/// `unset(path["KEY"])`: a flag by which the next iteration over the path
/// skips the key (Jinja does not change data).
struct Unset {
    base: String,
    key: String,
    flag: String,
}

pub struct Emitter {
    scope: Scope,
    out: String,
    notes: Vec<Note>,
    unsets: Vec<Unset>,
    /// Site template folder styles for `ShowHead()`.
    head_css: Vec<String>,
    /// Counter of `SetViewTarget` captures.
    views: usize,
    /// `foreach` depth: `break`/`continue` are translated only inside a loop.
    loops: usize,
    /// Block depth: `return` is translated only at the template's top level.
    depth: usize,
    /// The variable the template collects output in (`return $strReturn;`):
    /// appends to it are output right away; whether it has had output yet.
    sink: Option<(String, bool)>,
}

/// Text outside tags: opening `{{`, `{%`, `{#` must not become Jinja tags.
pub fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' && matches!(chars.peek(), Some('{' | '%' | '#')) {
            out.push_str("{{ \"{\" }}");
        } else {
            out.push(c);
        }
    }
    out
}

/// `$APPLICATION->IncludeComponent(…)`.
fn is_include(e: &Expr) -> bool {
    matches!(e, Expr::Method(obj, m, _)
        if matches!(&**obj, Expr::Var(v) if v == "APPLICATION")
            && m.eq_ignore_ascii_case("IncludeComponent"))
}

impl Emitter {
    pub fn new() -> Self {
        Emitter {
            scope: Scope::new(),
            out: String::new(),
            notes: Vec::new(),
            unsets: Vec::new(),
            head_css: Vec::new(),
            views: 0,
            loops: 0,
            depth: 0,
            sink: None,
        }
    }

    /// Site template: `ShowHead()` includes these styles from its folder.
    pub fn with_head_css(mut self, css: Vec<String>) -> Self {
        self.head_css = css;
        self
    }

    /// The finished template and notes.
    pub fn finish(self) -> (String, Vec<Note>) {
        let mut head = String::new();
        for u in &self.unsets {
            head.push_str(&format!("{{% set {} = false %}}", u.flag));
        }
        (head + &self.out, self.notes)
    }

    fn mark(&mut self, stmt: &Stmt, why: &str) {
        let src = stmt.src.replace("#}", "# }");
        self.out.push_str(&format!("{{# MIGRATE: {why}: {src} #}}"));
        self.notes.push(Note {
            line: stmt.line,
            text: format!("{why}: {}", short(&stmt.src)),
        });
    }

    pub fn block(&mut self, stmts: &[Stmt]) {
        self.depth += 1;
        let top = self.depth == 1;
        if top {
            self.sink = sink_of(stmts);
        }
        let mut at = 0;
        let mut exits = 0;
        while let Some(stmt) = stmts.get(at) {
            // Exit at the top level: nothing further is output.
            if top && matches!(stmt.kind, Kind::Return(_)) {
                break;
            }
            if let Some(cond) = early_return(stmt).filter(|_| top) {
                match self.scope.cond(cond) {
                    Ok(c) => {
                        self.out.push_str(&format!("{{% if not ({}) %}}", bare(c)));
                        exits += 1;
                    }
                    // An untranslated condition is false: the rest is output.
                    Err(Unsupported(why)) => self.mark(stmt, &format!("exit condition: {why}")),
                }
                at += 1;
                continue;
            }
            match self.view_target(stmts, at) {
                Some(taken) => at += taken,
                None => {
                    self.stmt(stmt);
                    at += 1;
                }
            }
        }
        self.out.push_str(&"{% endif %}".repeat(exits));
        self.depth -= 1;
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            Kind::Html(s) => self.out.push_str(&text(s)),
            Kind::Skip => {}
            Kind::Unknown => self.mark(stmt, "not parsed"),
            Kind::Jump(tag) if self.loops > 0 => self.out.push_str(&format!("{{% {tag} %}}")),
            Kind::Jump(tag) => self.mark(stmt, &format!("{tag} outside a loop")),
            Kind::Return(_) => self.mark(stmt, "return inside a condition or loop"),
            Kind::Echo(items) => {
                if let Err(Unsupported(why)) = self.echo(items) {
                    self.mark(stmt, &why);
                }
            }
            Kind::If(..) if is_guard(stmt) => {}
            Kind::If(branches, otherwise) => self.if_stmt(stmt, branches, otherwise.as_deref()),
            Kind::Foreach {
                subject,
                key,
                value,
                body,
            } => self.foreach(stmt, subject, key.as_deref(), value, body),
            Kind::For {
                var,
                start,
                end,
                inclusive,
                body,
            } => self.for_loop(stmt, var, start, end, *inclusive, body),
            // `$ElementID = $APPLICATION->IncludeComponent(…)` on a complex
            // template page: the block is output; the variable stays unknown,
            // and places that use it get their own notes.
            Kind::Expr(Expr::Assign(target, "=", call))
                if matches!(&**target, Expr::Var(_)) && is_include(call) =>
            {
                if let Err(Unsupported(why)) = self.expr_stmt(call) {
                    self.mark(stmt, &why);
                }
            }
            Kind::Expr(e) => {
                if let Err(Unsupported(why)) = self.expr_stmt(e) {
                    self.mark(stmt, &why);
                }
            }
        }
    }

    /// Output: a concatenation is split into parts, literals become text.
    fn echo(&mut self, items: &[Expr]) -> Result<(), Unsupported> {
        let mut parts = Vec::new();
        for item in items {
            flatten(item, &mut parts);
        }
        let mut out = String::new();
        for part in parts {
            match part {
                Expr::Str(s) => out.push_str(&text(&s)),
                e => {
                    let v = bare(self.scope.value(&e)?);
                    if Scope::self_safe(&e) || !self.scope.trusted(&e) {
                        out.push_str(&format!("{{{{ {v} }}}}"));
                    } else {
                        let v = if v.contains(' ') { format!("({v})") } else { v };
                        out.push_str(&format!("{{{{ {v}|safe }}}}"));
                    }
                }
            }
        }
        self.out.push_str(&out);
        Ok(())
    }

    fn if_stmt(&mut self, stmt: &Stmt, branches: &[(Expr, Vec<Stmt>)], otherwise: Option<&[Stmt]>) {
        for (i, (cond, body)) in branches.iter().enumerate() {
            let tag = if i == 0 { "if" } else { "elif" };
            match self.scope.cond(cond) {
                Ok(c) => self.out.push_str(&format!("{{% {tag} {} %}}", bare(c))),
                Err(Unsupported(why)) => {
                    // An untranslated condition is false: hide rather than show too much.
                    self.mark(stmt, &format!("condition: {why}"));
                    self.out.push_str(&format!("{{% {tag} false %}}"));
                }
            }
            self.block(body);
        }
        if let Some(body) = otherwise {
            self.out.push_str("{% else %}");
            self.block(body);
        }
        self.out.push_str("{% endif %}");
    }

    fn foreach(
        &mut self,
        stmt: &Stmt,
        subject: &Expr,
        key: Option<&str>,
        value: &str,
        body: &[Stmt],
    ) {
        let (source, origin) = match self.scope.value(subject) {
            Ok(v) => (bare(v), self.scope.origin(subject, true)),
            Err(Unsupported(why)) => {
                self.mark(stmt, &format!("loop: {why}"));
                ("[]".to_owned(), Origin::Other)
            }
        };
        let skipped: Vec<(String, String)> = self
            .unsets
            .iter()
            .filter(|u| u.base == source)
            .map(|u| (u.flag.clone(), u.key.clone()))
            .collect();
        let key_name = key.map_or_else(
            || {
                if skipped.is_empty() {
                    "_".to_owned()
                } else {
                    "bx_key".to_owned()
                }
            },
            crate::value::name,
        );
        let saved = self.scope.vars.clone();
        if let Some(k) = key {
            self.scope.vars.insert(k.to_owned(), Origin::Other);
        }
        self.scope.vars.insert(value.to_owned(), origin);
        let value_name = crate::value::name(value);
        self.out.push_str(&format!(
            "{{% for {key_name}, {value_name} in {source}|bx_pairs %}}"
        ));
        let guard: Vec<String> = skipped
            .iter()
            .map(|(flag, k)| format!("({flag} and {key_name} == {})", lit(k)))
            .collect();
        if !guard.is_empty() {
            self.out
                .push_str(&format!("{{% if not ({}) %}}", guard.join(" or ")));
        }
        self.loops += 1;
        self.block(body);
        self.loops -= 1;
        if !guard.is_empty() {
            self.out.push_str("{% endif %}");
        }
        self.out.push_str("{% endfor %}");
        self.scope.vars = saved;
    }

    fn expr_stmt(&mut self, e: &Expr) -> Result<(), Unsupported> {
        match e {
            Expr::Assign(target, op, v) if matches!((&**target, &self.sink), (Expr::Var(t), Some((s, _))) if t == s) => {
                self.sink_write(op, v)
            }
            Expr::Assign(target, op, v) => {
                let Expr::Var(var) = &**target else {
                    return Err(Unsupported("array change".into()));
                };
                let value = self.scope.value(v)?;
                let origin = self.scope.origin(v, false);
                let name = crate::value::name(var);
                let value = match *op {
                    "=" => bare(value),
                    ".=" if self.scope.vars.contains_key(var) => format!("{name} ~ {value}"),
                    op => return Err(Unsupported(format!("assignment {op}"))),
                };
                self.scope.vars.insert(var.clone(), origin);
                self.out.push_str(&format!("{{% set {name} = {value} %}}"));
                Ok(())
            }
            Expr::Method(obj, m, args) if matches!(&**obj, Expr::Var(v) if v == "this") => {
                match m.to_ascii_lowercase().as_str() {
                    "setframemode" | "adddeleteaction" => Ok(()),
                    "addeditaction" => {
                        let record = args.first().and_then(record_of).ok_or_else(|| {
                            Unsupported("AddEditAction not from the record's [\"ID\"]".into())
                        })?;
                        let path = self.scope.path(record)?;
                        self.out.push_str(&format!("{{{{ edit_area({path}) }}}}"));
                        Ok(())
                    }
                    _ => Err(Unsupported(format!("$this->{m}()"))),
                }
            }
            Expr::Method(obj, m, args)
                if matches!(&**obj, Expr::Var(v) if v == "APPLICATION")
                    && m.eq_ignore_ascii_case("IncludeComponent") =>
            {
                let call = self.component(args)?;
                self.out.push_str(&format!("{{{{ {call} }}}}"));
                Ok(())
            }
            Expr::Method(obj, m, args) if matches!(&**obj, Expr::Var(v) if v == "APPLICATION") => {
                let out = crate::site_calls::application(&self.scope, m, args, &self.head_css)?;
                self.out.push_str(&out);
                Ok(())
            }
            Expr::Method(obj, m, args) if crate::site_calls::is_asset(obj) => {
                let out = crate::site_calls::asset(&self.scope, m, args)?;
                self.out.push_str(&out);
                Ok(())
            }
            Expr::Call(f, args) if f.eq_ignore_ascii_case("unset") => self.unset(args),
            Expr::Call(f, _) if f.eq_ignore_ascii_case("IncludeTemplateLangFile") => Ok(()),
            Expr::Static(c, m, _)
                if c.ends_with("Loc") && m.eq_ignore_ascii_case("loadMessages") =>
            {
                Ok(())
            }
            _ => Err(Unsupported("a statement without output".into())),
        }
    }

    fn unset(&mut self, args: &[Expr]) -> Result<(), Unsupported> {
        for arg in args {
            let Expr::Index(base, Some(key)) = arg else {
                return Err(Unsupported("unset not of an array element".into()));
            };
            let Expr::Str(key) = &**key else {
                return Err(Unsupported("unset by a computed key".into()));
            };
            let base = bare(self.scope.path(base)?);
            let flag = format!("bx_unset_{}", self.unsets.len() + 1);
            self.out.push_str(&format!("{{% set {flag} = true %}}"));
            self.unsets.push(Unset {
                base,
                key: key.clone(),
                flag,
            });
        }
        Ok(())
    }
}

impl Default for Emitter {
    fn default() -> Self {
        Self::new()
    }
}

/// Output parts: `a . b` and strings with interpolations are split into pieces.
fn flatten(e: &Expr, out: &mut Vec<Expr>) {
    match e {
        Expr::Binary(".", a, b) => {
            flatten(a, out);
            flatten(b, out);
        }
        Expr::Interp(parts) => {
            for part in parts {
                match part {
                    Part::Lit(s) => out.push(Expr::Str(s.clone())),
                    Part::Expr(e) => out.push(e.clone()),
                }
            }
        }
        e => out.push(e.clone()),
    }
}
