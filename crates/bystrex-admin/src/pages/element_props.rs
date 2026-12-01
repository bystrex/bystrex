//! Element property fields in the form: the field kind follows the property type.

use bystrex_core::schema::{PropertySchema, PropertyType};

use crate::view::{Choice, Field};

/// Property input field by its type.
/// `files` are media library files for "file" properties: address and name.
pub(super) fn prop_field(p: &PropertySchema, values: Vec<String>, files: &[Choice]) -> Field {
    let name = format!("PROP[{}][]", p.code);
    let options = || {
        p.values
            .iter()
            .map(|v| Choice::new(v.clone(), v.clone()))
            .collect()
    };
    let field = match p.kind {
        PropertyType::Enum if p.multiple => {
            Field::new("multiselect", name, &p.name).options(options())
        }
        PropertyType::Enum => Field::new("select", name, &p.name)
            .options(options())
            .empty("(not set)"),
        PropertyType::Bool => Field::new("select", name, &p.name)
            .options(vec![Choice::new("Y", "Yes"), Choice::new("N", "No")])
            .empty("(not set)"),
        PropertyType::Text | PropertyType::Html => Field::new("textarea", name, &p.name),
        PropertyType::File => Field::new("media", name, &p.name)
            .options(files.to_vec())
            .hint("file address: pick from the media library (Content → Media library) or paste /upload/…"),
        PropertyType::Number => Field::new("number", name, &p.name),
        PropertyType::Date => Field::new("text", name, &p.name).hint("DD.MM.YYYY HH:MI:SS"),
        PropertyType::Element => Field::new("text", name, &p.name).hint("Element ID"),
        PropertyType::Section => Field::new("text", name, &p.name).hint("Section ID"),
        PropertyType::String | PropertyType::Reference => Field::new("text", name, &p.name),
    };
    let field = field.required(p.required);
    match field.kind {
        "readonly" => {
            let text = values.join(", ");
            field.value(text)
        }
        "multiselect" => field.values(values),
        // A multiple property: all values and an empty field for a new one.
        _ if p.multiple => {
            let mut all = values;
            all.push(String::new());
            Field {
                kind: match field.kind {
                    "textarea" => "multitextarea",
                    "media" => "multimedia",
                    _ => "multitext",
                },
                ..field
            }
            .values(all)
        }
        _ => {
            let first = values.into_iter().next().unwrap_or_default();
            field.value(first)
        }
    }
}
