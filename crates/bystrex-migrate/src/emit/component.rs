//! Bitrix component call → Bystrex block.

use super::Emitter;
use crate::ast::Expr;
use crate::value::{bare, lit, Unsupported};

impl Emitter {
    /// `$APPLICATION->IncludeComponent("ns:name", "tpl", array(...), ...)`.
    /// A core component becomes a core block (`bitrix:breadcrumb` → `bx:breadcrumbs`); the
    /// template is passed only if the block gives the template a Bitrix `arResult`.
    pub(super) fn component(&self, args: &[Expr]) -> Result<String, Unsupported> {
        let (Some(Expr::Str(name)), Some(tpl)) = (args.first(), args.get(1)) else {
            return Err(Unsupported("a component without a literal name".into()));
        };
        let core = matches!(name.split_once(':'), Some(("bitrix" | "bx", _)));
        let (name, templates) = if core {
            match bystrex_core::core_blocks::resolve(name) {
                Some(block) => (
                    format!("bx:{block}"),
                    bystrex_core::core_blocks::compat_templates(block),
                ),
                None => {
                    return Err(Unsupported(format!(
                    "component {name} is not in the Bystrex core: replace it with a block or your own component"
                )))
                }
            }
        } else {
            (name.clone(), true)
        };
        let mut out = vec![lit(&name)];
        match tpl {
            Expr::Str(t) if t.is_empty() || t == ".default" || !templates => {}
            Expr::Str(t) => out.push(format!("template={}", lit(t))),
            _ => {
                return Err(Unsupported(
                    "the component template is not a literal".into(),
                ))
            }
        }
        match args.get(2) {
            None => {}
            Some(Expr::Array(items)) => {
                for (key, v) in items {
                    match key {
                        Some(Expr::Str(k))
                            if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                                && k.starts_with(|c: char| c.is_ascii_alphabetic()) =>
                        {
                            out.push(format!("{k}={}", bare(self.scope.value(v)?)));
                        }
                        _ => {
                            return Err(Unsupported("a component parameter without a name".into()))
                        }
                    }
                }
            }
            Some(_) => {
                return Err(Unsupported(
                    "the component parameters are not a literal".into(),
                ))
            }
        }
        Ok(format!("block({})", out.join(", ")))
    }
}
