//! Enabling and disabling a module: the `[modules] disabled` list in `bystrex.toml`.
//! The file is edited line by line to keep comments and key order.

use std::path::Path;

/// Writes the module into `disabled` or removes it from there.
pub fn set_enabled(root: &Path, id: &str, enabled: bool) -> std::io::Result<()> {
    let path = root.join("bystrex.toml");
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, edit(&text, id, enabled))
}

fn header(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix('[')?.strip_suffix(']').map(str::trim)
}

/// Values of the `disabled = [...]` array, possibly over several lines.
fn parse_list(text: &str) -> Vec<String> {
    let inner = text.split_once('[').map_or("", |(_, rest)| {
        rest.rsplit_once(']').map_or(rest, |(v, _)| v)
    });
    inner
        .split(',')
        .map(|v| {
            v.split('#')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_owned()
        })
        .filter(|v| !v.is_empty())
        .collect()
}

fn render(list: &[String]) -> String {
    let items: Vec<String> = list.iter().map(|v| format!("\"{v}\"")).collect();
    format!("disabled = [{}]", items.join(", "))
}

pub(crate) fn edit(text: &str, id: &str, enabled: bool) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let section = lines.iter().position(|l| header(l) == Some("modules"));
    let update = |mut list: Vec<String>| {
        list.retain(|v| v != id);
        if !enabled {
            list.push(id.to_owned());
        }
        list
    };
    let mut out: Vec<String> = Vec::new();
    match section {
        None => {
            out.extend(lines.iter().map(|l| (*l).to_owned()));
            if enabled {
                return text.to_owned();
            }
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push("[modules]".into());
            out.push(render(&update(Vec::new())));
        }
        Some(start) => {
            let end = lines[start + 1..]
                .iter()
                .position(|l| header(l).is_some())
                .map_or(lines.len(), |p| start + 1 + p);
            let found = (start + 1..end).find(|&i| {
                let t = lines[i].trim_start();
                t.strip_prefix("disabled")
                    .is_some_and(|r| r.trim_start().starts_with('='))
            });
            out.extend(lines[..=start].iter().map(|l| (*l).to_owned()));
            match found {
                Some(i) => {
                    // The array may span several lines, up to the closing bracket.
                    let mut last = i;
                    while last < end && !lines[last].split('#').next().unwrap_or("").contains(']') {
                        last += 1;
                    }
                    let last = last.min(end - 1);
                    out.extend(lines[start + 1..i].iter().map(|l| (*l).to_owned()));
                    let list = update(parse_list(&lines[i..=last].join("\n")));
                    if !list.is_empty() {
                        out.push(render(&list));
                    }
                    out.extend(lines[last + 1..].iter().map(|l| (*l).to_owned()));
                }
                None => {
                    // After the section's last non-empty key.
                    let at = (start + 1..end)
                        .rev()
                        .find(|&i| !lines[i].trim().is_empty())
                        .map_or(start + 1, |i| i + 1);
                    out.extend(lines[start + 1..at].iter().map(|l| (*l).to_owned()));
                    if !enabled {
                        out.push(render(&update(Vec::new())));
                    }
                    out.extend(lines[at..].iter().map(|l| (*l).to_owned()));
                }
            }
        }
    }
    let mut result = out.join("\n");
    result.push('\n');
    result
}

#[cfg(test)]
mod tests {
    use super::edit;

    #[test]
    fn toggles_without_losing_comments() {
        let text = "# site\n[site]\nname = \"A\"\n\n[modules]\ncatalog = true # catalog\n\n[search]\nurl = \"/s/\"\n";
        let off = edit(text, "acme.hello", false);
        assert!(
            off.contains("catalog = true # catalog\ndisabled = [\"acme.hello\"]\n"),
            "{off}"
        );
        let more = edit(&off, "acme.calc", false);
        assert!(
            more.contains("disabled = [\"acme.hello\", \"acme.calc\"]"),
            "{more}"
        );
        let on = edit(&edit(&more, "acme.calc", true), "acme.hello", true);
        assert_eq!(on, text);

        let bare = edit("[site]\nname = \"A\"\n", "acme.hello", false);
        assert_eq!(
            bare,
            "[site]\nname = \"A\"\n\n[modules]\ndisabled = [\"acme.hello\"]\n"
        );
        let multi = "[modules]\ndisabled = [\n  \"a.b\",\n  \"c.d\",\n]\n[x]\n";
        assert_eq!(
            edit(multi, "a.b", true),
            "[modules]\ndisabled = [\"c.d\"]\n[x]\n"
        );
    }
}
