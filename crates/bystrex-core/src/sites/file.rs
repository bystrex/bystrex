//! Writing sites to `bystrex.toml`: the `[site]`, `[[site]]` and `[site.*]` sections
//! are replaced with new ones, the rest of the file with comments stays as it was.

use serde::Serialize;

use super::SiteConfig;

#[derive(Serialize)]
struct Sites<'a> {
    #[serde(serialize_with = "super::serialize")]
    site: &'a [SiteConfig],
}

/// Section name of a header line: `[site]` → `site`, `[[site.template_rule]]` → `site.template_rule`.
fn header(line: &str) -> Option<&str> {
    let t = line.trim();
    let t = t.split_once('#').map_or(t, |(head, _)| head).trim_end();
    let inner = t.strip_prefix("[[").and_then(|t| t.strip_suffix("]]"));
    inner
        .or_else(|| t.strip_prefix('[').and_then(|t| t.strip_suffix(']')))
        .map(str::trim)
}

fn is_site(name: &str) -> bool {
    name == "site" || name.starts_with("site.")
}

/// `bystrex.toml` text with the new sites in place of the old ones.
pub fn replace(text: &str, sites: &[SiteConfig]) -> Result<String, toml::ser::Error> {
    let block = toml::to_string(&Sites { site: sites })?;
    let mut out = String::with_capacity(text.len() + block.len());
    let mut inside = false;
    let mut placed = false;
    let mut kept_tail = false;
    for line in text.split_inclusive('\n') {
        match header(line) {
            Some(name) if is_site(name) => {
                inside = true;
                if !placed {
                    out.push_str(&block);
                    placed = true;
                }
            }
            Some(_) => {
                if inside && !kept_tail {
                    out.push('\n');
                }
                inside = false;
                kept_tail = false;
                out.push_str(line);
            }
            None if inside => {
                // Comments at the end of a section belong to the next one: keep them.
                if line.trim_start().starts_with('#') {
                    if !kept_tail {
                        out.push('\n');
                        kept_tail = true;
                    }
                    out.push_str(line);
                }
            }
            None => out.push_str(line),
        }
    }
    if !placed {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
        out.push_str(&block);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    const FILE: &str = "# Site settings\n\n[site]\nname = \"A\" # name\nlang = \"ru\"\n\n# Server\n[server]\nbind = \"127.0.0.1:8080\"\n";

    #[test]
    fn replaces_only_sites() {
        let mut config = Config::parse(FILE).unwrap();
        config.sites[0].name = "B".into();
        config.sites.push(SiteConfig {
            id: "s2".into(),
            site_dir: "/en".into(),
            ..SiteConfig::default()
        });
        let text = replace(FILE, &config.sites).unwrap();
        assert!(text.starts_with("# Site settings\n\n[[site]]\n"), "{text}");
        assert!(text.contains("\n# Server\n[server]\nbind"), "{text}");
        assert!(!text.contains("name = \"A\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap(), config);

        // Back to one site: a [site] table; writing again changes nothing.
        config.sites.truncate(1);
        let back = replace(&text, &config.sites).unwrap();
        assert!(
            back.contains("[site]\n") && !back.contains("[[site]]"),
            "{back}"
        );
        assert_eq!(replace(&back, &config.sites).unwrap(), back);
        assert_eq!(Config::parse(&back).unwrap(), config);
    }

    #[test]
    fn appends_when_missing() {
        let text = replace(
            "[server]\nbind = \"127.0.0.1:1\"\n",
            &[SiteConfig::default()],
        )
        .unwrap();
        assert!(text.ends_with("\n\n[site]\nid = \"s1\"\nname = \"Bystrex\"\nbase_url = \"http://localhost:8080\"\nsite_dir = \"\"\nlang = \"ru\"\n"), "{text}");
    }
}
