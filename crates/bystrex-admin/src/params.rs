//! Request parameters and form fields (`application/x-www-form-urlencoded`):
//! repeated keys are kept, since row checkboxes and multiple values arrive that way.

use percent_encoding::percent_decode_str;

#[derive(Debug, Clone, Default)]
pub struct Params(pub Vec<(String, String)>);

impl Params {
    pub fn parse(text: &str) -> Self {
        let decode = |s: &str| {
            percent_decode_str(&s.replace('+', " "))
                .decode_utf8_lossy()
                .into_owned()
        };
        Self(
            text.split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (decode(key), decode(value))
                })
                .collect(),
        )
    }

    /// The first value of a key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// The first value of a key; missing means an empty string.
    pub fn text(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().trim().to_owned()
    }

    /// All values of a key.
    pub fn all(&self, key: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(|v| v.trim().parse().ok())
    }

    /// A `Y` checkbox (the last value: a hidden `N` before the checkbox gives "off").
    pub fn flag(&self, key: &str) -> bool {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .is_some_and(|(_, v)| v == "Y")
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| k == key)
    }

    /// Keys like `PREFIX[name]` or `PREFIX[name][]`: name → values in order.
    pub fn nested(&self, prefix: &str) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for (key, value) in &self.0 {
            let Some(rest) = key.strip_prefix(prefix).and_then(|r| r.strip_prefix('[')) else {
                continue;
            };
            let Some((name, _)) = rest.split_once(']') else {
                continue;
            };
            match out.iter_mut().find(|(n, _)| n == name) {
                Some((_, values)) => values.push(value.clone()),
                None => out.push((name.to_owned(), vec![value.clone()])),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_and_nested_keys() {
        let p = Params::parse("ID=1&ID=2&ACTIVE=N&ACTIVE=Y&PROP%5BTAGS%5D%5B%5D=a&PROP%5BTAGS%5D%5B%5D=b+c&PROP%5BSRC%5D=x");
        assert_eq!(p.all("ID"), vec!["1", "2"]);
        assert!(p.flag("ACTIVE"));
        assert_eq!(
            p.nested("PROP"),
            vec![
                ("TAGS".into(), vec!["a".into(), "b c".into()]),
                ("SRC".into(), vec!["x".into()])
            ]
        );
    }
}
