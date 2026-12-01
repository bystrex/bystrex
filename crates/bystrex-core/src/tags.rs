//! Element and page tags (`TAGS` in Bitrix): a comma-separated string.
//! Spaces around a tag are removed, empty ones and repeats are dropped; the stored
//! string looks like `office, city`.

/// Maximum length of the tags string: extra tags at the end are dropped whole.
pub const MAX_LEN: usize = 255;

/// Tags from a comma-separated string, in order of first appearance, without repeats.
pub fn split(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if !out.iter().any(|t| t == tag) {
            out.push(tag.to_owned());
        }
    }
    out
}

/// The string for storage: `None` if there are no tags.
pub fn normalize(text: &str) -> Option<String> {
    let mut out = String::new();
    for tag in split(text) {
        let extra = if out.is_empty() { 0 } else { 2 };
        if out.chars().count() + extra + tag.chars().count() > MAX_LEN {
            break;
        }
        if extra > 0 {
            out.push_str(", ");
        }
        out.push_str(&tag);
    }
    (!out.is_empty()).then_some(out)
}

/// Tag key for search: case-insensitive.
pub fn key(tag: &str) -> String {
    tag.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_normalize() {
        assert_eq!(split(" office,, city ,office"), ["office", "city"]);
        assert_eq!(
            normalize(" office,, city ,office").as_deref(),
            Some("office, city")
        );
        assert_eq!(normalize(" , "), None);
        let long = (0..100)
            .map(|i| format!("tag{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let kept = normalize(&long).unwrap_or_default();
        assert!(kept.chars().count() <= MAX_LEN, "{kept}");
        assert!(kept.ends_with(|c: char| c.is_ascii_digit()), "{kept}");
        assert_eq!(key(" Office"), "office");
    }
}
