//! Strings in the previous system's form: selective
//! and standard escaping, "text → HTML", counter plural forms,
//! the edit area identifier.

/// Ready entities whose ampersand selective escaping doubles.
const KNOWN: &[&str] = &[
    "&amp;", "&lt;", "&gt;", "&quot;", "&#34;", "&#x22;", "&#39;", "&#x27;",
];

/// Selective escaping of query fields: `<`, `>`, `"` and ready entities
/// from `KNOWN`; a lone `&`, `'` and other entities (`&#169;`) are left alone.
pub fn escape_ex(s: &str) -> String {
    if !s.contains(['&', '<', '>', '"']) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '&' => {
                let entity = KNOWN.iter().any(|e| rest.starts_with(e));
                out.push_str(if entity { "&amp;" } else { "&" });
            }
            c => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Length of a ready entity at the start of the string: `&name;`, `&#123;`, `&#x1F;`.
fn entity_len(s: &str) -> Option<usize> {
    let body = s.strip_prefix('&')?;
    let end = body.find(';')?;
    let name = &body[..end];
    let ok = match name.strip_prefix('#') {
        Some(num) => match num.strip_prefix(['x', 'X']) {
            Some(hex) => {
                !hex.is_empty() && hex.len() <= 6 && hex.chars().all(|c| c.is_ascii_hexdigit())
            }
            None => !num.is_empty() && num.len() <= 7 && num.chars().all(|c| c.is_ascii_digit()),
        },
        None => {
            !name.is_empty() && name.len() <= 31 && name.chars().all(|c| c.is_ascii_alphanumeric())
        }
    };
    ok.then_some(end + 2)
}

/// Standard escaping without double encoding (SEO template values):
/// ready entities stay as they are.
pub fn escape_seo(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let mut step = c.len_utf8();
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '&' => match entity_len(rest) {
                Some(len) => {
                    out.push_str(&rest[..len]);
                    step = len;
                }
                None => out.push_str("&amp;"),
            },
            c => out.push(c),
        }
        rest = &rest[step..];
    }
    out
}

/// The reverse of escaping: `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&#039;` and
/// `&amp;` in one pass, so `&amp;lt;` becomes `&lt;`, not `<`.
pub fn unescape(s: &str) -> String {
    const PAIRS: &[(&str, char)] = &[
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&#39;", '\''),
        ("&#039;", '\''),
    ];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match PAIRS.iter().find(|(e, _)| rest.starts_with(e)) {
            Some((e, c)) => {
                out.push(*c);
                rest = &rest[e.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Standard escaping: `&`, `<`, `>`, `"`; `'` is left alone.
pub fn escape_std(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// "Text → HTML" for fields of type `text`.
pub fn text_to_html(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len() + 16);
    for (n, line) in s.split('\n').enumerate() {
        if n > 0 {
            out.push_str("<br />\n");
        }
        line_to_html(line, &mut out);
    }
    out
}

fn line_to_html(line: &str, out: &mut String) {
    let mut words = line.split(' ').peekable();
    let mut first = true;
    let mut spaces = 0usize;
    while let Some(word) = words.next() {
        if word.is_empty() && words.peek().is_some() {
            spaces += 1;
            continue;
        }
        if !first {
            if spaces == 0 {
                out.push(' ');
            } else {
                out.push_str(&"&nbsp;".repeat(spaces + 1));
            }
        }
        spaces = 0;
        first = false;
        if word.starts_with("http://") || word.starts_with("https://") {
            out.push_str("<a class=\"txttohtmllink\" href=\"");
            out.push_str(word);
            out.push_str("\">");
            out.push_str(word);
            out.push_str("</a>");
        } else {
            out.push_str(&escape_ex(word));
        }
    }
}

/// Plural form by number: `one` (1, 21), `few` (2–4, 22–24), `many` (0, 5–20, 11–19).
pub fn plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    if (11..=19).contains(&(n % 100)) {
        return many;
    }
    match n % 10 {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// CRC-32 (IEEE), like the PHP `crc32` function.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Edit area identifier: `bx_<crc32("<ns:comp>_<N>")>_<ID>`, where `N` is
/// the sequence number of the component include on the page.
pub fn edit_area_id(component: &str, n: u32, id: i64) -> String {
    format!("bx_{}_{id}", crc32(format!("{component}_{n}").as_bytes()))
}
