//! Handler registrations (`AddEventHandler`, `EventManager::addEventHandler`):
//! module, event and call target.

use std::ops::Range;

use super::{lit, Handler, Target, Tok, Walk};

impl Walk<'_> {
    /// `AddEventHandler("module", "Event", handler)`, with `i` on the function name.
    pub(super) fn handler(&mut self, i: usize) {
        let Some(&close) = self.pairs.get(&(i + 1)) else {
            return;
        };
        let args = self.args(i + 1, close);
        let (Some(module), Some(event)) = (
            args.first()
                .and_then(|a| self.toks.get(a.start))
                .and_then(lit),
            args.get(1)
                .and_then(|a| self.toks.get(a.start))
                .and_then(lit),
        ) else {
            return;
        };
        let (module, event) = (module.to_owned(), event.to_owned());
        let (target, body) = match args.get(2) {
            Some(arg) => self.target(arg.clone()),
            None => (
                Target::Unknown {
                    text: String::new(),
                },
                None,
            ),
        };
        // Bitrix event names are case-insensitive; the draft gets the canonical one.
        let found = bystrex_core::events::EVENTS.iter().find_map(|d| {
            let b = d.bitrix.iter().find(|b| b.eq_ignore_ascii_case(&event))?;
            Some((d.name, *b))
        });
        let bystrex = found.map(|(name, _)| name);
        let event = found.map_or(event, |(_, b)| b.to_owned());
        let line = self.toks[i].line;
        let param = "arFields".to_owned();
        let handler = Handler {
            line,
            module,
            event,
            target,
            bystrex,
            body,
            param,
        };
        self.out.handlers.push(handler);
    }

    /// Arguments between the `open` and `close` brackets: token ranges.
    fn args(&self, open: usize, close: usize) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        let (mut start, mut j) = (open + 1, open + 1);
        while j < close {
            if let Some(&end) = self.pairs.get(&j) {
                j = end + 1;
                continue;
            }
            if self.is(j, ",") {
                out.push(start..j);
                start = j + 1;
            }
            j += 1;
        }
        if start < close {
            out.push(start..close);
        }
        out
    }

    fn target(&self, arg: Range<usize>) -> (Target, Option<Range<usize>>) {
        let first = arg.start;
        let unknown = || Target::Unknown {
            text: self.text(first, arg.end.saturating_sub(1)),
        };
        if arg.len() == 1 {
            if let Some(s) = self.toks.get(first).and_then(lit) {
                return match s.split_once("::") {
                    Some((class, method)) => (method_target(class, method), None),
                    None => (Target::Function { name: s.to_owned() }, None),
                };
            }
        }
        let word = self.ident(first).map(str::to_ascii_lowercase);
        let open = match word.as_deref() {
            Some("array") if self.is(first + 1, "(") => Some(first + 1),
            None if self.is(first, "[") => Some(first),
            Some("function" | "fn" | "static") => {
                let (a, b) = (&self.toks[first], &self.toks[arg.end - 1]);
                return (Target::Closure, Some(a.start..b.end));
            }
            _ => None,
        };
        let Some(open) = open else {
            return (unknown(), None);
        };
        let Some(&close) = self.pairs.get(&open) else {
            return (unknown(), None);
        };
        let items = self.args(open, close);
        let (Some(c), Some(m)) = (items.first(), items.get(1)) else {
            return (unknown(), None);
        };
        let class = match (self.tok(c.start), c.len()) {
            (Some(Tok::Str(_)), 1) => self.toks.get(c.start).and_then(lit).map(str::to_owned),
            (Some(Tok::Ident(name)), 3) if self.is(c.start + 1, "::") => Some(name.clone()),
            _ => None,
        };
        let method = self.toks.get(m.start).and_then(lit);
        match (class, method) {
            (Some(class), Some(method)) => (method_target(&class, method), None),
            _ => (unknown(), None),
        }
    }
}

fn method_target(class: &str, method: &str) -> Target {
    Target::Method {
        class: class.trim_start_matches('\\').to_owned(),
        method: method.to_owned(),
    }
}
