//! A reference table record (`highloadblock_row_edit.php`): external code, name,
//! sort and `UF_*` fields from `schema/<code>.toml`. Values are checked by
//! field type; a file comes from the media library.

use axum::response::Response;
use bystrex_core::migrate_reference::ReferenceItemRecord;
use bystrex_core::schema::{PropertySchema, PropertyType, ReferenceSchema};
use bystrex_db::references::{self, ItemInput};
use bystrex_db::{groups, media};
use serde_json::{json, Map, Value};

use super::element_props::prop_field;
use super::references::{edit_url, reference, require, rows_url, MODULE};
use super::Page;
use crate::error::AdminError;
use crate::see_other;
use crate::view::{Choice, Field, FormView, Link, Tab};

/// Form values: field code → texts.
type Texts = Vec<(String, Vec<String>)>;

async fn texts(
    page: &Page<'_>,
    r: &ReferenceSchema,
    props: &Map<String, Value>,
) -> Result<Texts, AdminError> {
    let mut out = Vec::new();
    for p in &r.properties {
        let raw = match props.get(&p.code) {
            Some(Value::Array(items)) => items.clone(),
            Some(Value::Null) | None => Vec::new(),
            Some(one) => vec![one.clone()],
        };
        let mut values = Vec::new();
        for v in raw {
            values.push(match (&p.kind, v) {
                (PropertyType::Bool, Value::Bool(b)) => if b { "Y" } else { "N" }.to_owned(),
                // A file by ID is shown as an address: that is how the media library field picks it.
                (PropertyType::File, Value::Number(n)) => match n.as_i64() {
                    Some(id) => media::get(page.db, id)
                        .await?
                        .map_or_else(|| id.to_string(), |i| i.url()),
                    None => n.to_string(),
                },
                (_, Value::String(s)) => s,
                (_, other) => other.to_string(),
            });
        }
        out.push((p.code.clone(), values));
    }
    Ok(out)
}

/// A date `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`.
fn iso_date(text: &str) -> Option<String> {
    let t = text.trim().replacen(' ', "T", 1);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let date_ok = |d: &str| {
        let parts: Vec<&str> = d.split('-').collect();
        parts.len() == 3
            && parts[0].len() == 4
            && parts[1].len() == 2
            && parts[2].len() == 2
            && parts.iter().all(|p| digits(p))
            && (1..=12).contains(&parts[1].parse::<u8>().unwrap_or(0))
            && (1..=31).contains(&parts[2].parse::<u8>().unwrap_or(0))
    };
    let ok = match t.split_once('T') {
        None => date_ok(&t),
        Some((d, time)) => {
            let hms: Vec<&str> = time.split(':').collect();
            date_ok(d)
                && hms.len() == 3
                && hms.iter().all(|p| p.len() == 2 && digits(p))
                && hms[0] < "24"
                && hms[1] < "60"
                && hms[2] < "60"
        }
    };
    ok.then_some(t)
}

/// A field value for storage or an error text.
async fn typed(
    page: &Page<'_>,
    p: &PropertySchema,
    raw: &str,
) -> Result<Result<Value, String>, AdminError> {
    let bad = |what: &str| Err(format!("{}: {what}", p.name));
    Ok(match p.kind {
        PropertyType::Enum if p.values.iter().any(|v| v == raw) => Ok(json!(raw)),
        PropertyType::Enum => bad("no such option"),
        PropertyType::Bool => match raw {
            "Y" => Ok(json!(true)),
            "N" => Ok(json!(false)),
            _ => bad("expected \"Yes\" or \"No\""),
        },
        PropertyType::Number => match raw.replace(',', ".").parse::<f64>() {
            Ok(n) if n.is_finite() && n.fract() == 0.0 && n.abs() < 9e15 => Ok(json!(n as i64)),
            Ok(n) if n.is_finite() => Ok(json!(n)),
            _ => bad("expected a number"),
        },
        PropertyType::Date => iso_date(raw)
            .map(Value::String)
            .map_or_else(|| bad("a date as YYYY-MM-DD or YYYY-MM-DDTHH:MM:SS"), Ok),
        PropertyType::Element | PropertyType::Section => match raw.parse::<i64>() {
            Ok(id) if id > 0 => Ok(json!(id)),
            _ => bad("expected an ID"),
        },
        // Only a media library file: by ID or by address /upload/….
        PropertyType::File => {
            let found = match raw.parse::<i64>() {
                Ok(id) => media::get(page.db, id).await?,
                Err(_) => match raw.strip_prefix("/upload/") {
                    Some(path) => media::by_path(page.db, path).await?,
                    None => None,
                },
            };
            match found {
                Some(item) => Ok(json!(item.id)),
                None => bad("the file is not in the media library"),
            }
        }
        _ if raw
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t') =>
        {
            bad("invalid characters")
        }
        _ => Ok(json!(raw)),
    })
}

/// Record fields from the form and errors.
async fn props_from(
    page: &Page<'_>,
    r: &ReferenceSchema,
    sent: &Texts,
) -> Result<(Map<String, Value>, Vec<String>), AdminError> {
    let mut props = Map::new();
    let mut errors = Vec::new();
    for p in &r.properties {
        let mut values = Vec::new();
        let raw = sent
            .iter()
            .find(|(c, _)| *c == p.code)
            .map(|(_, v)| v.as_slice())
            .unwrap_or_default();
        for text in raw.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            match typed(page, p, text).await? {
                Ok(v) => values.push(v),
                Err(e) => errors.push(e),
            }
        }
        if values.is_empty() {
            if p.required {
                errors.push(format!("{}: required field", p.name));
            }
        } else if p.multiple {
            props.insert(p.code.clone(), Value::Array(values));
        } else {
            props.insert(p.code.clone(), values.swap_remove(0));
        }
    }
    Ok((props, errors))
}

async fn view(
    page: &Page<'_>,
    r: &ReferenceSchema,
    id: Option<i64>,
    input: &ItemInput,
    sent: &Texts,
    errors: Vec<String>,
) -> Result<FormView, AdminError> {
    let mut fields = Vec::new();
    if let Some(id) = id {
        fields.push(Field::readonly("ID", id.to_string()));
    }
    fields.push(
        Field::new("text", "UF_XML_ID", "External code")
            .value(&input.xml_id)
            .required(true)
            .hint("element properties hold it"),
    );
    fields.push(
        Field::new("text", "UF_NAME", "Name")
            .value(&input.name)
            .required(true),
    );
    fields.push(Field::new("number", "UF_SORT", "Sort").value(input.sort.to_string()));
    let files: Vec<Choice> = if r.properties.iter().any(|p| p.kind == PropertyType::File) {
        media::list(page.db, &media::Query::default(), 500, 0)
            .await?
            .into_iter()
            .map(|i| Choice::new(i.url(), i.name))
            .collect()
    } else {
        Vec::new()
    };
    for p in &r.properties {
        let values = sent
            .iter()
            .find(|(c, _)| *c == p.code)
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let field = prop_field(p, values, &files);
        // A record field is `UF_*`, not an element property.
        let name = field.name.replacen("PROP[", "UF[", 1);
        fields.push(Field { name, ..field });
    }
    Ok(FormView {
        title: match id {
            Some(id) => format!("{}: record #{id}", r.name),
            None => format!("{}: new record", r.name),
        },
        tabs: vec![Tab::new("edit1", "Record", fields)],
        errors,
        notice: (page.req.query.get("saved") == Some("Y")).then(|| "Changes saved.".into()),
        links: vec![Link::new("Records", rows_url(&r.code))],
        back_url: rows_url(&r.code),
        active_tab: "edit1".into(),
        ..FormView::default()
    })
}

pub(crate) async fn edit(page: &Page<'_>) -> Result<Response, AdminError> {
    let writable = require(page, 'R').await? >= groups::FULL_MODULE;
    let r = reference(page)?;
    let id = page.req.query.int("ID");
    let current = match id {
        Some(id) => Some(
            references::get(page.db, id)
                .await?
                .filter(|i| i.reference == r.code)
                .ok_or(AdminError::NotFound)?,
        ),
        None => None,
    };
    if !page.req.is_post() {
        let (input, sent) = match current {
            Some(item) => {
                let sent = texts(page, r, &item.props).await?;
                (
                    ItemInput {
                        xml_id: item.xml_id,
                        name: item.name,
                        sort: item.sort,
                        props: item.props,
                    },
                    sent,
                )
            }
            None => (
                ItemInput {
                    sort: 100,
                    ..ItemInput::default()
                },
                Vec::new(),
            ),
        };
        let errors = if writable {
            Vec::new()
        } else {
            vec!["Insufficient permissions to edit.".into()]
        };
        return page
            .form(&view(page, r, id, &input, &sent, errors).await?)
            .await;
    }
    if !writable {
        return Err(AdminError::Forbidden);
    }
    let form = &page.req.form;
    let sent = form.nested("UF");
    let (props, mut errors) = props_from(page, r, &sent).await?;
    let input = ItemInput {
        xml_id: form.text("UF_XML_ID"),
        name: form.text("UF_NAME"),
        sort: form
            .get("UF_SORT")
            .map_or(Some(100), |s| {
                if s.trim().is_empty() {
                    Some(100)
                } else {
                    s.trim().parse().ok()
                }
            })
            .unwrap_or_else(|| {
                errors.push("Sort: an integer is expected".into());
                100
            }),
        props,
    };
    // The same limits as for migration: lengths, control characters, field size.
    let record = ReferenceItemRecord {
        reference: r.code.clone(),
        id: None,
        xml_id: input.xml_id.clone(),
        name: input.name.clone(),
        sort: input.sort,
        props: input.props.clone(),
    };
    errors.extend(record.invalid());
    if errors.is_empty() {
        match references::save(page.db, &r.code, id, &input).await? {
            Ok(saved) => {
                let action = if id.is_some() {
                    "reference_item.update"
                } else {
                    "reference_item.add"
                };
                page.log(MODULE, action, "reference_item", saved, &input.xml_id)
                    .await?;
                let to = if form.has("apply") {
                    format!("{}&saved=Y", edit_url(&r.code, Some(saved)))
                } else {
                    rows_url(&r.code)
                };
                return Ok(see_other(&to));
            }
            Err(why) => errors.push(why),
        }
    }
    page.form(&view(page, r, id, &input, &sent, errors).await?)
        .await
}
