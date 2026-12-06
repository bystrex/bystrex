//! Models of the common admin screens: list and form.
//! Each section builds them from its data; the look is set by `list.html` and `form.html`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    pub title: String,
    pub url: String,
}

impl Link {
    pub fn new(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: url.into(),
        }
    }
}

/// A choice option: value and label.
#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub value: String,
    pub title: String,
}

impl Choice {
    pub fn new(value: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            title: title.into(),
        }
    }
}

/// A form or filter field.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Field {
    /// `text`, `number`, `textarea`, `checkbox`, `select`, `multiselect`, `password`,
    /// `readonly`, `heading`, `multitext`, `date`, `grid`.
    pub kind: &'static str,
    pub name: String,
    pub label: String,
    pub value: String,
    /// Values of a multiple field and selected list options.
    pub values: Vec<String>,
    pub options: Vec<Choice>,
    pub required: bool,
    pub hint: Option<String>,
    /// An empty list option ("(not set)").
    pub empty: Option<String>,
    /// An inline-edited table (`kind = "grid"`): the "Properties" tab.
    pub grid: Option<Grid>,
}

/// A field table: a row is a set of fields under column headers.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Grid {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Field>>,
}

impl Field {
    pub fn new(kind: &'static str, name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn values(mut self, values: Vec<String>) -> Self {
        self.values = values;
        self
    }

    pub fn options(mut self, options: Vec<Choice>) -> Self {
        self.options = options;
        self
    }

    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn empty(mut self, title: impl Into<String>) -> Self {
        self.empty = Some(title.into());
        self
    }

    /// A checkbox: value `Y` if checked.
    pub fn checked(mut self, on: bool) -> Self {
        self.value = if on { "Y" } else { "N" }.into();
        self
    }

    pub fn heading(title: impl Into<String>) -> Self {
        Self::new("heading", "", title)
    }

    pub fn readonly(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self::new("readonly", "", label).value(value)
    }

    pub fn grid(label: impl Into<String>, grid: Grid) -> Self {
        Self {
            grid: Some(grid),
            ..Self::new("grid", "", label)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Column {
    pub title: String,
    /// Column sort link; `None` means the column is not sortable.
    pub sort_url: Option<String>,
    /// `asc` / `desc` if the list is sorted by this column.
    pub sorted: Option<&'static str>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Cell {
    pub text: String,
    pub url: Option<String>,
    /// `flag` is "Yes/No", `num` is a right-aligned number.
    pub kind: &'static str,
}

impl Cell {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn link(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            url: Some(url.into()),
            kind: "",
        }
    }

    pub fn flag(on: bool) -> Self {
        Self {
            text: if on { "Yes" } else { "No" }.into(),
            url: None,
            kind: "flag",
        }
    }

    pub fn num(n: i64) -> Self {
        Self {
            text: n.to_string(),
            url: None,
            kind: "num",
        }
    }

    /// An image thumbnail; `text` is the label for screen readers.
    pub fn image(url: impl Into<String>, alt: impl Into<String>) -> Self {
        Self {
            text: alt.into(),
            url: Some(url.into()),
            kind: "image",
        }
    }
}

/// A row menu action: a link or a list form submission with `row_action=<action>:<id>`.
#[derive(Debug, Clone, Serialize)]
pub struct RowAction {
    pub title: String,
    pub url: Option<String>,
    pub action: Option<String>,
    pub confirm: Option<String>,
}

impl RowAction {
    pub fn link(title: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: Some(url.into()),
            action: None,
            confirm: None,
        }
    }

    pub fn post(title: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            url: None,
            action: Some(action.into()),
            confirm: None,
        }
    }

    pub fn confirm(mut self, text: impl Into<String>) -> Self {
        self.confirm = Some(text.into());
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: String,
    pub cells: Vec<Cell>,
    pub actions: Vec<RowAction>,
    /// Opened by double-clicking the row.
    pub edit_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageLink {
    pub num: u64,
    pub url: String,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pager {
    pub page: u64,
    pub pages: u64,
    pub total: u64,
    pub links: Vec<PageLink>,
    pub prev: Option<String>,
    pub next: Option<String>,
}

impl Pager {
    /// Pagination; `url(n)` is the address of page `n`.
    pub fn new(page: u64, size: u64, total: u64, url: impl Fn(u64) -> String) -> Self {
        let pages = total.div_ceil(size.max(1)).max(1);
        let page = page.clamp(1, pages);
        let from = page.saturating_sub(4).max(1);
        let to = (from + 8).min(pages);
        Self {
            page,
            pages,
            total,
            links: (from..=to)
                .map(|n| PageLink {
                    num: n,
                    url: url(n),
                    current: n == page,
                })
                .collect(),
            prev: (page > 1).then(|| url(page - 1)),
            next: (page < pages).then(|| url(page + 1)),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ListView {
    pub title: String,
    pub buttons: Vec<Link>,
    /// Filter fields and hidden parameters of the filter form.
    pub filter: Vec<Field>,
    pub filter_hidden: Vec<Choice>,
    pub reset_url: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// Group actions under the list.
    pub actions: Vec<Choice>,
    /// Section for the "Move to section" action.
    pub sections: Vec<Choice>,
    pub pager: Option<Pager>,
    pub notice: Option<String>,
    pub errors: Vec<String>,
    /// The "Configure" dialog: columns, sorting, page size.
    pub settings: Option<crate::list_settings::ListSettings>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub fields: Vec<Field>,
}

impl Tab {
    pub fn new(id: &str, title: impl Into<String>, fields: Vec<Field>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            fields,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct FormView {
    pub title: String,
    pub tabs: Vec<Tab>,
    pub errors: Vec<String>,
    pub notice: Option<String>,
    /// Links above the form: "Copy", "Delete", ...
    pub links: Vec<Link>,
    pub back_url: String,
    /// Show the "Save and add" button.
    pub save_and_add: bool,
    /// The tab opened after "Apply".
    pub active_tab: String,
    pub hidden: Vec<Choice>,
    /// A form with files: `enctype="multipart/form-data"`.
    pub multipart: bool,
    /// A view without saving: no "Save" and "Apply" buttons.
    pub readonly: bool,
}

/// Bitrix error messages (`text<br>text<br>`), one per line.
pub fn split_errors(message: &str) -> Vec<String> {
    message
        .split("<br>")
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect()
}
