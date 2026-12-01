//! Symbolic code transliteration settings on the infoblock "Fields" tab:
//! elements and sections have the same set; the form field names
//! differ by prefix (`TRANS_LEN` and `SECTION_TRANS_LEN`).

use bystrex_core::translit::CodeSettings;

use crate::params::Params;
use crate::view::{Choice, Field};

/// Settings from the form; without the checkbox, transliteration is off.
pub(super) fn from_form(form: &Params, prefix: &str) -> Option<CodeSettings> {
    let key = |name: &str| format!("{prefix}{name}");
    form.flag(&key("CODE_TRANSLIT")).then(|| {
        CodeSettings {
            max_len: form
                .int(&key("TRANS_LEN"))
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            case: form.text(&key("TRANS_CASE")),
            space: form.text(&key("TRANS_SPACE")),
            other: form.text(&key("TRANS_OTHER")),
            dedupe: form.flag(&key("TRANS_EAT")),
        }
        .normalized()
    })
}

/// Form fields; `what` is "element" or "section".
pub(super) fn fields(prefix: &str, what: &str, current: Option<&CodeSettings>) -> Vec<Field> {
    let key = |name: &str| format!("{prefix}{name}");
    let code = current.cloned().unwrap_or_default();
    vec![
        Field::new(
            "checkbox",
            key("CODE_TRANSLIT"),
            format!("Transliterate from the name when adding {what}"),
        )
        .checked(current.is_some()),
        Field::new("number", key("TRANS_LEN"), "Maximum result length")
            .value(code.max_len.to_string()),
        Field::new("select", key("TRANS_CASE"), "Case")
            .options(vec![
                Choice::new("L", "to lower"),
                Choice::new("U", "to upper"),
                Choice::new("", "keep"),
            ])
            .value(code.case),
        Field::new("text", key("TRANS_SPACE"), "Space replacement").value(code.space),
        Field::new(
            "text",
            key("TRANS_OTHER"),
            "Replacement for other characters",
        )
        .value(code.other),
        Field::new(
            "checkbox",
            key("TRANS_EAT"),
            "Remove extra replacement characters",
        )
        .checked(code.dedupe),
    ]
}
