//! The "Trade catalog" tab of a catalog element: weight in grams and sides in
//! millimetres (`CAT_WEIGHT`, `CAT_LENGTH`, `CAT_WIDTH`, `CAT_HEIGHT`). They
//! give the parcel for delivery services.

use bystrex_db::sale::delivery::{self, Sizes};

use super::Page;
use crate::error::AdminError;
use crate::params::Params;
use crate::view::{Field, Tab};

const FIELDS: [(&str, &str); 4] = [
    ("CAT_WEIGHT", "Weight, g"),
    ("CAT_LENGTH", "Length, mm"),
    ("CAT_WIDTH", "Width, mm"),
    ("CAT_HEIGHT", "Height, mm"),
];
const MAX: i64 = 10_000_000;

/// Whether the element form has the tab.
pub(super) async fn applies(page: &Page<'_>, iblock: i64) -> Result<bool, AdminError> {
    Ok(page.site.project.config.modules.catalog && delivery::is_catalog(page.db, iblock).await?)
}

fn text(v: Option<i64>) -> String {
    v.map(|n| n.to_string()).unwrap_or_default()
}

/// The tab: values from the form after a refused save, otherwise from the product.
pub(super) async fn tab(page: &Page<'_>, id: Option<i64>) -> Result<Tab, AdminError> {
    let values: Vec<String> = if page.req.is_post() {
        FIELDS
            .iter()
            .map(|(name, _)| page.req.form.text(name))
            .collect()
    } else {
        let s = match id {
            Some(id) => delivery::sizes(page.db, id).await?,
            None => Sizes::default(),
        };
        [s.weight, s.length, s.width, s.height]
            .into_iter()
            .map(text)
            .collect()
    };
    let fields = FIELDS
        .iter()
        .zip(values)
        .map(|((name, label), value)| {
            Field::new("text", *name, *label)
                .value(value)
                .hint("empty: not set")
        })
        .collect();
    Ok(Tab::new("cat_edit", "Trade catalog", fields))
}

/// The sizes from the form, or the errors of the fields that do not parse.
pub(super) fn parse(form: &Params) -> Result<Sizes, Vec<String>> {
    let mut errors = Vec::new();
    let mut read = |name: &str, label: &str| {
        let raw = form.text(name);
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        match raw.parse::<i64>() {
            Ok(n) if (0..=MAX).contains(&n) => Some(n),
            _ => {
                errors.push(format!(
                    "{label}: a whole number from 0 to {MAX} is expected."
                ));
                None
            }
        }
    };
    let s = Sizes {
        weight: read(FIELDS[0].0, FIELDS[0].1),
        length: read(FIELDS[1].0, FIELDS[1].1),
        width: read(FIELDS[2].0, FIELDS[2].1),
        height: read(FIELDS[3].0, FIELDS[3].1),
    };
    if errors.is_empty() {
        Ok(s)
    } else {
        Err(errors)
    }
}
