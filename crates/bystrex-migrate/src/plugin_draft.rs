//! Draft JS plugin and the `MIGRATION.md` section from the PHP analysis.
//!
//! The original PHP goes into the draft only as `//` comment lines: anything
//! that ends a line in JS (`\r`, U+2028, U+2029) is replaced with a space, so
//! text from the file cannot become plugin code.

use std::fmt::Write as _;

use crate::plugin::{Analysis, Handler, Target};

/// PHP lines of one handler in the draft.
const MAX_BODY_LINES: usize = 200;
/// PHP lines of a component file in the draft.
pub(crate) const MAX_FILE_LINES: usize = 2000;

/// Summary: how much was migrated and how much is left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Summary {
    pub handlers: usize,
    /// Event handlers with no Bystrex equivalent.
    pub handlers_without_event: usize,
    pub calls: usize,
    /// API calls missing from the Bitrix layer.
    pub calls_missing: usize,
    pub blockers: usize,
    pub includes: usize,
    /// Number of `// MIGRATE:` places in the draft.
    pub migrate_marks: usize,
}

impl Analysis {
    pub fn summary(&self, draft: &str) -> Summary {
        Summary {
            handlers: self.handlers.len(),
            handlers_without_event: self.handlers.iter().filter(|h| h.bystrex.is_none()).count(),
            calls: self.calls.len(),
            calls_missing: self.calls.iter().filter(|c| c.js.is_none()).count(),
            blockers: self.blockers.len(),
            includes: self.includes.len(),
            migrate_marks: draft.matches("// MIGRATE:").count(),
        }
    }
}

/// A comment line: without JS line breaks.
pub(crate) fn safe(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .collect()
}

fn js_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_owned())
}

fn js_ident(s: &str) -> String {
    let ok = !s.is_empty()
        && s.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
        && !s.starts_with(|c: char| c.is_ascii_digit());
    if ok {
        s.to_owned()
    } else {
        "arFields".to_owned()
    }
}

pub fn target_name(target: &Target) -> String {
    match target {
        Target::Function { name } => name.clone(),
        Target::Method { class, method } => format!("{class}::{method}"),
        Target::Closure => "closure".to_owned(),
        Target::Unknown { text } => text.clone(),
    }
}

/// Draft `local/php_interface/<name>.js` from parsing `file`.
/// `allowed` tells whether a Bystrex event is available on this site: events of a
/// disabled module stay a comment, otherwise the draft would not load.
pub fn draft(file: &str, src: &str, analysis: &Analysis, allowed: &dyn Fn(&str) -> bool) -> String {
    let file = safe(file);
    let mut out = String::new();
    let _ = writeln!(out, "// @ts-check");
    let _ = writeln!(out, "// Draft from {file} (bystrex migrate plugin).");
    let _ = writeln!(
        out,
        "// MIGRATE marks the places a developer or an AI agent moves by hand; the original PHP is"
    );
    let _ = writeln!(
        out,
        "// in the `//|` comments. When no places remain, the draft is ready."
    );
    marks(&mut out, &file, analysis);
    for h in &analysis.handlers {
        out.push('\n');
        handler(&mut out, &file, src, h, allowed);
    }
    out
}

/// MIGRATE marks about what cannot be migrated mechanically: non-portable places,
/// file includes, API calls without an equivalent. `file` is already free of line breaks.
pub(crate) fn marks(out: &mut String, file: &str, analysis: &Analysis) {
    for b in &analysis.blockers {
        let _ = writeln!(
            out,
            "// MIGRATE: {file}:{} — {}: `{}`; {}",
            b.line,
            b.what,
            safe(&b.code),
            b.instead
        );
    }
    for inc in &analysis.includes {
        let _ = writeln!(
            out,
            "// MIGRATE: {file}:{} — includes the file `{}`: migrate it too (`bystrex migrate plugin`)",
            inc.line,
            safe(&inc.code)
        );
    }
    for c in analysis.calls.iter().filter(|c| c.js.is_none()) {
        let _ = writeln!(
            out,
            "// MIGRATE: {file}:{} — `{}` is not in the Bitrix API layer: replace it with `bystrex.*`",
            c.line,
            safe(&c.php)
        );
    }
}

fn handler(out: &mut String, file: &str, src: &str, h: &Handler, allowed: &dyn Fn(&str) -> bool) {
    let name = safe(&target_name(&h.target));
    let body = h.body.as_ref().and_then(|r| src.get(r.clone()));
    let what = if body.is_some() {
        "port the body below"
    } else {
        "the body is not in this file — find it and port it"
    };
    match h.bystrex {
        Some(event) if !allowed(event) => {
            let _ = writeln!(
                out,
                "// MIGRATE: {file}:{} — handler `{name}` ({} → {event}): an event of a module \
                 which is disabled on the site; enable the module in `[modules]` of bystrex.toml and \
                 port the handler",
                h.line,
                safe(&h.event)
            );
            comment_body(out, body, "", MAX_BODY_LINES);
        }
        Some(event) => {
            let _ = writeln!(
                out,
                "// MIGRATE: {file}:{} — handler `{name}` ({} → {event}): {what}",
                h.line,
                safe(&h.event)
            );
            let _ = writeln!(
                out,
                "AddEventHandler({}, {}, function ({}) {{",
                js_string(&h.module),
                js_string(&h.event),
                js_ident(&h.param)
            );
            comment_body(out, body, "  ", MAX_BODY_LINES);
            let _ = writeln!(out, "}});");
        }
        None => {
            let _ = writeln!(
                out,
                "// MIGRATE: {file}:{} — Bystrex has no {}/{} event: port handler `{name}` \
                 to another event or to a module",
                h.line,
                safe(&h.module),
                safe(&h.event)
            );
            comment_body(out, body, "", MAX_BODY_LINES);
        }
    }
}

pub(crate) fn comment_body(out: &mut String, body: Option<&str>, indent: &str, max: usize) {
    let Some(body) = body else {
        return;
    };
    let lines: Vec<&str> = body.lines().collect();
    // The declaration line's indentation is removed from all lines so the method body
    // does not drift right; lines indented less (heredoc text) stay as they are.
    let indent_of = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let margin = lines.first().map_or(0, |l| indent_of(l));
    for line in lines.iter().take(max) {
        let text = &line[margin.min(indent_of(line))..];
        let _ = writeln!(out, "{indent}//| {}", safe(text.trim_end()));
    }
    if lines.len() > max {
        let _ = writeln!(out, "{indent}//| … {} more lines", lines.len() - max);
    }
}

/// The `MIGRATION.md` section: a checklist and a task for an AI agent.
pub fn markdown(file: &str, target: &str, analysis: &Analysis, summary: &Summary) -> String {
    let (file, target) = (safe(file).replace('`', "'"), safe(target).replace('`', "'"));
    let mut out = format!("## Code `{file}`\n\n");
    let _ = writeln!(
        out,
        "Draft: `{target}`. Handlers: {} (without a Bystrex equivalent: {}); API calls: {} \
         (not in the layer: {}); places that need manual work: {}; included files: {}.\n",
        summary.handlers,
        summary.handlers_without_event,
        summary.calls,
        summary.calls_missing,
        summary.blockers,
        summary.includes
    );
    let tick = |s: &str| safe(s).replace('`', "'");
    for h in &analysis.handlers {
        let event = h
            .bystrex
            .map_or("no equivalent".to_owned(), |e| format!("`{e}`"));
        let _ = writeln!(
            out,
            "- [ ] line {}: `{}` on {}/{} → {event}",
            h.line,
            tick(&target_name(&h.target)),
            tick(&h.module),
            tick(&h.event)
        );
    }
    for b in &analysis.blockers {
        let _ = writeln!(
            out,
            "- [ ] line {}: {} `{}` — {}",
            b.line,
            b.what,
            tick(&b.code),
            b.instead
        );
    }
    for i in &analysis.includes {
        let _ = writeln!(out, "- [ ] line {}: includes `{}`", i.line, tick(&i.code));
    }
    let _ = writeln!(
        out,
        "\nTask for the AI agent: \"Port the code from `{target}`: for each `// MIGRATE:` comment \
         rewrite the PHP from the `//|` lines in JS with the API from `bystrex.d.ts`, delete the copied PHP comments, \
         get a clean `bystrex check` and run `bystrex test`\".\n"
    );
    out
}
