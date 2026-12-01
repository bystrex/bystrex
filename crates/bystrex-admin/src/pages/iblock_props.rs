//! The "Properties" tab of the infoblock settings: a table edited
//! inline. Row `n` holds fields `P<n>_NAME`, `P<n>_TYPE`, ...; the row count is `P_COUNT`.
//! An existing property's code does not change (otherwise it is a different property).

use bystrex_core::schema::{is_code, PropertySchema, PropertyType};

use crate::params::Params;
use crate::view::{Choice, Field, Grid};

/// Empty rows for new properties.
const NEW_ROWS: usize = 3;

const TYPES: &[(PropertyType, &str, &str)] = &[
    (PropertyType::String, "string", "String"),
    (PropertyType::Number, "number", "Number"),
    (PropertyType::Enum, "enum", "List"),
    (PropertyType::File, "file", "File"),
    (PropertyType::Section, "section", "Section links"),
    (PropertyType::Element, "element", "Element link"),
    (PropertyType::Text, "text", "Text"),
    (PropertyType::Html, "html", "HTML/text"),
    (PropertyType::Date, "date", "Date"),
    (PropertyType::Bool, "bool", "Yes/No"),
    (PropertyType::Reference, "reference", "Reference table"),
];

fn type_key(kind: PropertyType) -> &'static str {
    TYPES
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map_or("string", |(_, key, _)| key)
}

fn type_name(kind: PropertyType) -> &'static str {
    TYPES
        .iter()
        .find(|(k, _, _)| *k == kind)
        .map_or("", |(_, _, name)| name)
}

/// A table row: a property (or an empty row for a new one) and its number.
fn row(
    n: usize,
    p: Option<&PropertySchema>,
    references: &[String],
) -> (Vec<Field>, Option<Choice>) {
    let name = |field: &str| format!("P{n}_{field}");
    let flag = |field: &str, on: bool| Field::new("checkbox", name(field), "").checked(on);
    let (code, hidden) = match p {
        Some(p) => (
            Field::readonly("", &p.code),
            Some(Choice::new(name("CODE"), &p.code)),
        ),
        None => (Field::new("text", name("CODE"), ""), None),
    };
    let mut refs = vec![Choice::new("", "—")];
    refs.extend(references.iter().map(|r| Choice::new(r, r)));
    let fields = vec![
        Field::new("text", name("NAME"), "").value(p.map(|p| p.name.clone()).unwrap_or_default()),
        Field::new("select", name("TYPE"), "")
            .options(
                TYPES
                    .iter()
                    .map(|(_, key, title)| Choice::new(*key, *title))
                    .collect(),
            )
            .value(type_key(p.map_or(PropertyType::String, |p| p.kind))),
        flag("MULTIPLE", p.is_some_and(|p| p.multiple)),
        flag("REQUIRED", p.is_some_and(|p| p.required)),
        flag("FILTERABLE", p.is_some_and(|p| p.filterable)),
        flag("SORTABLE", p.is_some_and(|p| p.sortable)),
        code,
        Field::new("textarea", name("VALUES"), "")
            .value(p.map(|p| p.values.join("\n")).unwrap_or_default()),
        Field::new("select", name("REFERENCE"), "")
            .options(refs)
            .value(p.and_then(|p| p.reference.clone()).unwrap_or_default()),
        if p.is_some() {
            flag("DEL", false)
        } else {
            Field::readonly("", "")
        },
    ];
    (fields, hidden)
}

const COLUMNS: &[&str] = &[
    "Name",
    "Type",
    "Mult.",
    "Req.",
    "Filter",
    "Sort",
    "Code",
    "List values",
    "Reference table",
    "Del.",
];

/// Tab fields and hidden form fields (codes of existing properties, row count).
pub(super) fn tab(
    own: &[PropertySchema],
    auto: &[PropertySchema],
    references: &[String],
) -> (Vec<Field>, Vec<Choice>) {
    let mut rows = Vec::new();
    let mut hidden = Vec::new();
    let total = own.len() + NEW_ROWS;
    for n in 0..total {
        let (fields, code) = row(n, own.get(n), references);
        rows.push(fields);
        hidden.extend(code);
    }
    hidden.push(Choice::new("P_COUNT", total.to_string()));
    let mut out = vec![Field::grid(
        "Properties",
        Grid {
            columns: COLUMNS.iter().map(|c| (*c).to_owned()).collect(),
            rows,
        },
    )
    .hint(
        "List values, one per line. \"Filter\" puts the property in the smart filter, \
         \"Sort\" lets the list be sorted by the property.",
    )];
    if !auto.is_empty() {
        out.push(Field::heading(
            "Properties from the 1C exchange (the .auto.toml file, written by the core)",
        ));
        out.push(Field::grid(
            "",
            Grid {
                columns: vec!["Name".into(), "Type".into(), "Code".into()],
                rows: auto
                    .iter()
                    .map(|p| {
                        vec![
                            Field::readonly("", &p.name),
                            Field::readonly("", type_name(p.kind)),
                            Field::readonly("", &p.code),
                        ]
                    })
                    .collect(),
            },
        ));
    }
    (out, hidden)
}

/// Properties from the form. `own` holds the previous properties of the hand-written file: they keep
/// fields not in the table (external value codes, previous IDs).
pub(super) fn from_form(
    form: &Params,
    own: &[PropertySchema],
) -> (Vec<PropertySchema>, Vec<String>) {
    let count = form
        .int("P_COUNT")
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
        .min(1000);
    let mut out: Vec<PropertySchema> = Vec::new();
    let mut errors = Vec::new();
    for n in 0..count {
        let key = |field: &str| format!("P{n}_{field}");
        let code = form.text(&key("CODE"));
        let name = form.text(&key("NAME"));
        if code.is_empty() && name.is_empty() {
            continue;
        }
        if form.flag(&key("DEL")) {
            continue;
        }
        if !is_code(&code) {
            errors.push(format!(
                "Property \"{name}\": code \"{code}\": ASCII letters, digits and _ are allowed, not starting with a digit."
            ));
            continue;
        }
        if name.is_empty() {
            errors.push(format!("Property {code}: the name is not filled in."));
        }
        if out.iter().any(|p| p.code == code) {
            errors.push(format!("Property {code} is specified twice."));
            continue;
        }
        let kind = TYPES
            .iter()
            .find(|(_, k, _)| Some(*k) == form.get(&key("TYPE")))
            .map_or(PropertyType::String, |(kind, _, _)| *kind);
        let values: Vec<String> = form
            .text(&key("VALUES"))
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        let reference = Some(form.text(&key("REFERENCE"))).filter(|r| !r.is_empty());
        let mut p = own
            .iter()
            .find(|p| p.code == code)
            .cloned()
            .unwrap_or_else(|| PropertySchema {
                code: code.clone(),
                name: String::new(),
                kind,
                multiple: false,
                required: false,
                filterable: false,
                sortable: false,
                reference: None,
                values: Vec::new(),
                value_xml_ids: Default::default(),
                value_ids: Default::default(),
                legacy_id: None,
            });
        p.name = name;
        p.kind = kind;
        p.multiple = form.flag(&key("MULTIPLE"));
        p.required = form.flag(&key("REQUIRED"));
        p.filterable = form.flag(&key("FILTERABLE"));
        p.sortable = form.flag(&key("SORTABLE"));
        p.reference = (kind == PropertyType::Reference)
            .then_some(reference)
            .flatten();
        p.values = if kind == PropertyType::Enum {
            values
        } else {
            Vec::new()
        };
        p.value_xml_ids.retain(|v, _| p.values.contains(v));
        p.value_ids.retain(|v, _| p.values.contains(v));
        if kind == PropertyType::Enum && p.values.is_empty() {
            errors.push(format!("Property {code}: the list has no values."));
        }
        out.push(p);
    }
    (out, errors)
}
