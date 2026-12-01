//! Deferred output, Bitrix's `$APPLICATION->ShowViewContent` and `$this->SetViewTarget`:
//! a component template puts HTML under a name, the site header shows
//! it anywhere on the page, even above the component itself.
//!
//! `{{ bx_view_show("sidebar") }}` leaves a marker, `{{ bx_view_add("sidebar",
//! html, 500) }}` adds content; after rendering the markers are replaced
//! with content in ascending position order, equal ones in insertion order. A marker
//! carries a random value of one render, so the page or record text
//! cannot pass itself off as a marker.

use minijinja::{Environment, Error, ErrorKind, Value};

/// The default position, as in Bitrix.
const DEFAULT_POS: i64 = 500;
const MAX_NAME: usize = 64;
/// Limits per page.
const MAX_ITEMS: usize = 1000;
const MAX_BYTES: usize = 8 * 1024 * 1024;

struct Item {
    name: String,
    pos: i64,
    html: String,
}

/// The content of one page's output areas.
pub(crate) struct Views {
    /// `None` means no random value was obtained: output is disabled.
    nonce: Option<String>,
    items: Vec<Item>,
    bytes: usize,
}

impl Default for Views {
    fn default() -> Self {
        let mut buf = [0u8; 16];
        let nonce = getrandom::getrandom(&mut buf)
            .ok()
            .map(|()| buf.iter().map(|b| format!("{b:02x}")).collect());
        Views {
            nonce,
            items: Vec::new(),
            bytes: 0,
        }
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message.into())
}

/// An area name: Latin letters, digits, `_`, `-`, `.`.
fn check_name(name: &str) -> Result<(), Error> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    ok.then_some(()).ok_or_else(|| {
        invalid(format!(
            "view area name {name:?}: Latin letters, digits, _ - ."
        ))
    })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

impl Views {
    fn marker(&self, name: &str) -> Option<String> {
        let nonce = self.nonce.as_ref()?;
        Some(format!("<!--bx-view:{nonce}:{name}-->"))
    }

    fn add(&mut self, name: &str, pos: i64, html: String) -> Result<(), Error> {
        if self.items.len() >= MAX_ITEMS || self.bytes + html.len() > MAX_BYTES {
            return Err(invalid("too much deferred output on the page"));
        }
        self.bytes += html.len();
        self.items.push(Item {
            name: name.to_owned(),
            pos,
            html,
        });
        Ok(())
    }

    fn content(&self, name: &str) -> String {
        let mut found: Vec<&Item> = self.items.iter().filter(|i| i.name == name).collect();
        found.sort_by_key(|i| i.pos);
        found.iter().map(|i| i.html.as_str()).collect()
    }

    /// Replaces markers with content; inserted content is not scanned again.
    pub(crate) fn apply(&self, html: String) -> String {
        let Some(nonce) = &self.nonce else {
            return html;
        };
        let prefix = format!("<!--bx-view:{nonce}:");
        if !html.contains(&prefix) {
            return html;
        }
        let mut out = String::with_capacity(html.len() + self.bytes);
        let mut rest = html.as_str();
        while let Some(at) = rest.find(&prefix) {
            out.push_str(&rest[..at]);
            let after = &rest[at + prefix.len()..];
            let Some(end) = after.find("-->") else {
                out.push_str(&rest[at..]);
                return out;
            };
            out.push_str(&self.content(&after[..end]));
            rest = &after[end + 3..];
        }
        out.push_str(rest);
        out
    }
}

/// Template functions: `bx_view_show(name)` and `bx_view_add(name, html, position)`.
/// Outside a page render the marker is empty and added content has nowhere to show.
pub fn register(env: &mut Environment<'static>) {
    env.add_function("bx_view_show", |name: &str| -> Result<Value, Error> {
        check_name(name)?;
        let marker = crate::assets::with_views(|v| v.marker(name)).flatten();
        Ok(Value::from_safe_string(marker.unwrap_or_default()))
    });
    env.add_function(
        "bx_view_add",
        |name: &str, html: Value, pos: Option<i64>| -> Result<Value, Error> {
            check_name(name)?;
            // A string not marked as safe is escaped.
            let html = match html.as_str() {
                Some(s) if html.is_safe() => s.to_owned(),
                Some(s) => escape(s),
                None if html.is_undefined() || html.is_none() => String::new(),
                None => escape(&html.to_string()),
            };
            let pos = pos.unwrap_or(DEFAULT_POS);
            crate::assets::with_views(|v| v.add(name, pos, html)).transpose()?;
            Ok(Value::from_safe_string(String::new()))
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_replaced_by_position_and_not_forged() {
        let mut views = Views::default();
        let side = views.marker("side").unwrap_or_default();
        let other = views.marker("empty").unwrap_or_default();
        let forged = "<!--bx-view:0000:side-->";
        assert!(views.add("side", 600, "<b>2</b>".into()).is_ok());
        assert!(views.add("side", 100, "<b>1</b>".into()).is_ok());
        assert!(views.add("side", 600, "<b>3</b>".into()).is_ok());
        assert!(views.add("nowhere", 1, "X".into()).is_ok());
        let html = format!("<h>{side}</h>{other}<p>{forged}</p>{side}");
        assert_eq!(
            views.apply(html),
            format!("<h><b>1</b><b>2</b><b>3</b></h><p>{forged}</p><b>1</b><b>2</b><b>3</b>")
        );
        assert!(check_name("a b").is_err());
        assert!(check_name("-->").is_err());
        assert!(check_name("side_bar-1.x").is_ok());
    }

    #[test]
    fn limits_hold() {
        let mut views = Views::default();
        for _ in 0..MAX_ITEMS {
            assert!(views.add("a", 0, String::new()).is_ok());
        }
        assert!(views.add("a", 0, String::new()).is_err());
        let mut views = Views::default();
        assert!(views.add("a", 0, "x".repeat(MAX_BYTES + 1)).is_err());
    }
}
