//! The host of a third-party module: only what is declared in
//! `install/module.toml`. Its own infoblocks (with the `<vendor>_<module>_` prefix) are always
//! available, site infoblocks by the `permissions.iblocks.read` and `write` lists.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bystrex_core::package::{options, Package};
use bystrex_db::{elements, iblocks};
use bystrex_js::Host;
use serde_json::{json, Value};

use crate::plugins::SiteHost;

pub(crate) struct ModuleHost {
    site: Arc<SiteHost>,
    root: PathBuf,
    package: Package,
    prefix: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Access {
    Read,
    Write,
}

impl ModuleHost {
    pub(crate) fn new(site: Arc<SiteHost>, root: &Path, package: Package) -> Self {
        let prefix = package.code_prefix();
        Self {
            site,
            root: root.to_path_buf(),
            package,
            prefix,
        }
    }

    fn denied(&self, method: &str, code: &str) -> String {
        format!(
            "bystrex.{method}: module {} has no access to infoblock \"{code}\" — add it to [permissions] iblocks in install/module.toml",
            self.package.id()
        )
    }

    fn allowed(&self, code: &str, access: Access) -> bool {
        let p = &self.package.manifest.permissions.iblocks;
        code.starts_with(&self.prefix)
            || p.write.iter().any(|c| c == code)
            || (access == Access::Read && p.read.iter().any(|c| c == code))
    }

    /// The infoblock code by ID.
    fn code_of(&self, id: i64) -> Result<Option<String>, String> {
        let rows = self
            .site
            .handle
            .block_on(iblocks::list(&self.site.db))
            .map_err(|e| e.to_string())?;
        Ok(rows.into_iter().find(|r| r.id == id).map(|r| r.code))
    }

    fn check_id(&self, method: &str, iblock_id: i64, access: Access) -> Result<(), String> {
        match self.code_of(iblock_id)? {
            Some(code) if self.allowed(&code, access) => Ok(()),
            Some(code) => Err(self.denied(method, &code)),
            None => Err(format!("bystrex.{method}: infoblock {iblock_id} not found")),
        }
    }

    /// A selection: the infoblock is required, as `iblock` or `IBLOCK_ID`/`IBLOCK_CODE` in the filter.
    fn check_list(&self, method: &str, args: &Value) -> Result<(), String> {
        let mut codes: Vec<String> = Vec::new();
        let mut ids: Vec<i64> = Vec::new();
        if let Some(code) = args["iblock"].as_str() {
            codes.push(code.to_owned());
        }
        let filter = &args["filter"];
        for key in ["IBLOCK_ID", "=IBLOCK_ID"] {
            collect_ids(&filter[key], &mut ids);
        }
        for key in ["IBLOCK_CODE", "=IBLOCK_CODE"] {
            match &filter[key] {
                Value::String(s) => codes.push(s.clone()),
                Value::Array(list) => {
                    codes.extend(list.iter().filter_map(|v| v.as_str().map(str::to_owned)))
                }
                _ => {}
            }
        }
        if codes.is_empty() && ids.is_empty() {
            return Err(format!(
                "bystrex.{method}: a module must specify the infoblock — iblock or IBLOCK_ID in the filter"
            ));
        }
        for code in &codes {
            if !self.allowed(code, Access::Read) {
                return Err(self.denied(method, code));
            }
        }
        for id in ids {
            self.check_id(method, id, Access::Read)?;
        }
        Ok(())
    }

    /// The infoblock of an existing element.
    fn element_iblock(&self, args: &Value) -> Result<Option<i64>, String> {
        let id = args["id"]
            .as_i64()
            .or_else(|| args["id"].as_str().and_then(|s| s.trim().parse().ok()));
        let Some(id) = id else {
            return Ok(None);
        };
        let row = self
            .site
            .handle
            .block_on(elements::by_id(&self.site.db, id))
            .map_err(|e| e.to_string())?;
        Ok(row.map(|e| e.iblock_id))
    }

    fn settings(&self, method: &str, args: &Value) -> Result<Value, String> {
        let id = self.package.id();
        if args["module"].as_str().is_some_and(|m| m != id) {
            return Err(format!(
                "bystrex.{method}: module {id} reads only its own settings"
            ));
        }
        let values = options::read(&self.root, &self.package);
        Ok(match method {
            "settings.all" => json!(values),
            _ => {
                let code = args["code"].as_str().unwrap_or_default();
                values.get(code).map_or(Value::Null, |v| json!(v))
            }
        })
    }
}

fn collect_ids(value: &Value, out: &mut Vec<i64>) {
    match value {
        Value::Number(n) => out.extend(n.as_i64()),
        Value::String(s) => out.extend(s.trim().parse::<i64>().ok()),
        Value::Array(list) => list.iter().for_each(|v| collect_ids(v, out)),
        _ => {}
    }
}

impl Host for ModuleHost {
    fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "settings.get" | "settings.all" => self.settings(method, &args),
            "module.included" => self.site.call(method, args),
            m if m.starts_with("currency.") => self.site.call(method, args),
            "mail.send" if self.package.manifest.permissions.mail => self.site.call(method, args),
            "iblock.list" | "iblock.count" | "iblock.page" => {
                self.check_list(method, &args)?;
                self.site.call(method, args)
            }
            "iblock.get" => {
                let found = self.site.call(method, args)?;
                if let Some(iblock) = found["IBLOCK_ID"].as_i64() {
                    self.check_id(method, iblock, Access::Read)?;
                }
                Ok(found)
            }
            "iblock.add" => {
                let mut ids = Vec::new();
                collect_ids(&args["IBLOCK_ID"], &mut ids);
                let Some(iblock) = ids.first() else {
                    return Err(format!("bystrex.{method}: IBLOCK_ID is required"));
                };
                self.check_id(method, *iblock, Access::Write)?;
                self.site.call(method, args)
            }
            "iblock.update" | "iblock.delete" => {
                if let Some(iblock) = self.element_iblock(&args)? {
                    self.check_id(method, iblock, Access::Write)?;
                }
                self.site.call(method, args)
            }
            _ => Err(format!(
                "bystrex.{method}: not available to module {} — not in [permissions] of install/module.toml",
                self.package.id()
            )),
        }
    }
}
