//! The list "Configure" dialog: columns and their order, sorting
//! and page size. Stored per "user + screen" pair; "Reset"
//! deletes personal settings. Address parameters (`by`, `order`, `SIZEN_1`)
//! override the saved ones while viewing.

use bystrex_db::user_options;
use serde::Serialize;
use serde_json::json;

use crate::error::AdminError;
use crate::pages::Page;
use crate::params::Params;
use crate::view::Choice;

/// A column that can be shown: label, query field, whether visible by default.
pub struct ColumnDef {
    pub title: &'static str,
    pub field: &'static str,
    pub default: bool,
}

/// "Records per page" options.
pub const SIZES: &[u64] = &[10, 20, 50, 100, 200, 500];

/// The list view in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Visible columns in order.
    pub columns: Vec<&'static str>,
    pub by: &'static str,
    pub desc: bool,
    pub size: u64,
}

/// A list screen: the name for storage and the column set.
pub struct Screen<'a> {
    pub key: String,
    pub defs: &'a [ColumnDef],
    pub by: &'static str,
    pub size: u64,
}

impl Screen<'_> {
    fn field(&self, name: &str) -> Option<&'static str> {
        self.defs
            .iter()
            .map(|d| d.field)
            .find(|f| f.eq_ignore_ascii_case(name))
    }

    fn defaults(&self) -> Settings {
        Settings {
            columns: self
                .defs
                .iter()
                .filter(|d| d.default)
                .map(|d| d.field)
                .collect(),
            by: self.by,
            desc: false,
            size: self.size,
        }
    }

    /// Saved settings: only known fields and allowed values.
    fn saved(&self, value: &serde_json::Value) -> Settings {
        let mut s = self.defaults();
        if let Some(cols) = value["columns"].as_array() {
            let mut columns = Vec::new();
            for f in cols.iter().filter_map(|c| c.as_str()) {
                if let Some(f) = self.field(f).filter(|f| !columns.contains(f)) {
                    columns.push(f);
                }
            }
            if !columns.is_empty() {
                s.columns = columns;
            }
        }
        if let Some(by) = value["by"].as_str().and_then(|b| self.field(b)) {
            s.by = by;
        }
        s.desc = value["order"] == "desc";
        if let Some(size) = value["size"].as_u64().filter(|n| SIZES.contains(n)) {
            s.size = size;
        }
        s
    }

    /// The list view: what the user saved, with address parameters on top.
    pub async fn load(&self, page: &Page<'_>, q: &Params) -> Result<Settings, AdminError> {
        let user = page.viewer.user.id;
        let mut s = match user_options::get(page.db, user, &self.key).await? {
            Some(v) => self.saved(&v),
            None => self.defaults(),
        };
        if let Some(by) = q.get("by").and_then(|b| self.field(b)) {
            s.by = by;
            s.desc = false;
        }
        if let Some(order) = q.get("order") {
            s.desc = order.eq_ignore_ascii_case("desc");
        }
        if let Some(size) = q
            .int("SIZEN_1")
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| (1..=500).contains(n))
        {
            s.size = size;
        }
        Ok(s)
    }

    /// The dialog form arrived (`list_settings`): saves or resets.
    /// `false` means it was not that form.
    pub async fn submit(&self, page: &Page<'_>) -> Result<bool, AdminError> {
        let form = &page.req.form;
        let user = page.viewer.user.id;
        match form.get("list_settings") {
            Some("reset") => user_options::delete(page.db, user, &self.key).await?,
            Some("save") => {
                let mut picked: Vec<(i64, usize, &'static str)> = Vec::new();
                for name in form.all("columns") {
                    let Some(f) = self.field(name) else { continue };
                    if picked.iter().any(|(_, _, p)| *p == f) {
                        continue;
                    }
                    let pos = form.int(&format!("pos_{f}")).unwrap_or(0).clamp(0, 1000);
                    picked.push((pos, picked.len(), f));
                }
                picked.sort();
                let columns: Vec<&str> = picked.iter().map(|(_, _, f)| *f).collect();
                let by = form
                    .get("by")
                    .and_then(|b| self.field(b))
                    .unwrap_or(self.by);
                let size = form
                    .int("size")
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| SIZES.contains(n))
                    .unwrap_or(self.size);
                let order = if form.get("order") == Some("desc") {
                    "desc"
                } else {
                    "asc"
                };
                let value = json!({"columns": columns, "by": by, "order": order, "size": size});
                user_options::set(page.db, user, &self.key, &value).await?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Dialog data for the template.
    pub fn view(&self, s: &Settings) -> ListSettings {
        let mut columns: Vec<SettingColumn> = self
            .defs
            .iter()
            .map(|d| {
                let at = s.columns.iter().position(|f| *f == d.field);
                SettingColumn {
                    field: d.field.into(),
                    title: d.title.into(),
                    shown: at.is_some(),
                    pos: at.map_or(0, |i| (i as u64 + 1) * 10),
                }
            })
            .collect();
        columns.sort_by_key(|c| (!c.shown, c.pos));
        ListSettings {
            columns,
            sort: self
                .defs
                .iter()
                .map(|d| Choice::new(d.field, d.title))
                .collect(),
            by: s.by.into(),
            desc: s.desc,
            size: s.size.to_string(),
            sizes: SIZES
                .iter()
                .map(|n| Choice::new(n.to_string(), n.to_string()))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SettingColumn {
    pub field: String,
    pub title: String,
    pub shown: bool,
    /// Order among visible ones: 10, 20, ...
    pub pos: u64,
}

/// The "Configure" dialog in the list template.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ListSettings {
    pub columns: Vec<SettingColumn>,
    pub sort: Vec<Choice>,
    pub by: String,
    pub desc: bool,
    pub size: String,
    pub sizes: Vec<Choice>,
}
