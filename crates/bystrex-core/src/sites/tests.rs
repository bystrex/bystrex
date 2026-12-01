use super::*;
use crate::config::Config;

const TWO: &str = r#"
[[site]]
id = "s1"
name = "Shop"
default = true

[[site]]
id = "s2"
name = "English"
site_dir = "/en"
lang = "en"
template = "english"

[[site.template_rule]]
template = "print"
sort = 10
condition = "param"
value = "print=Y"

[[site]]
id = "s3"
name = "Wholesale"
domains = ["opt.example.com", "*.opt.example.com"]
sort = 50
"#;

fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn one_table_or_many() {
    let one = Config::parse("[site]\nname = \"A\"\n").unwrap();
    assert_eq!(one.sites.len(), 1);
    assert_eq!(one.site().id, "s1");
    assert_eq!(one.site().name, "A");
    let text = toml::to_string(&one).unwrap();
    assert!(
        text.contains("[site]") && !text.contains("[[site]]"),
        "{text}"
    );

    let many = Config::parse(TWO).unwrap();
    assert!(many.problems().is_empty(), "{:?}", many.problems());
    assert_eq!(many.sites.len(), 3);
    assert_eq!(many.site().name, "Shop");
    let text = toml::to_string(&many).unwrap();
    assert!(
        text.contains("[[site]]") && text.contains("[[site.template_rule]]"),
        "{text}"
    );
    assert_eq!(Config::parse(&text).unwrap(), many);

    // An error inside a site stays clear rather than "no variant matched".
    let bad = Config::parse("[[site]]\nnam = \"A\"\n").unwrap_err();
    assert!(bad.message().contains("nam"), "{}", bad.message());
    assert_eq!(Config::parse("").unwrap().site().id, "s1");
}

#[test]
fn site_by_domain_and_dir() {
    let config = Config::parse(TWO).unwrap();
    let id = |host: Option<&str>, path: &str| {
        config.sites[resolve(&config.sites, host, path)].id.clone()
    };
    assert_eq!(id(Some("example.com"), "/"), "s1");
    assert_eq!(id(Some("example.com"), "/en/about/"), "s2");
    assert_eq!(id(Some("example.com"), "/en"), "s2");
    assert_eq!(id(Some("example.com"), "/english/"), "s1");
    assert_eq!(id(Some("opt.example.com:8080"), "/"), "s3");
    assert_eq!(id(Some("Shop.Opt.Example.com"), "/catalog/"), "s3");
    // The folder is more specific than the domain: /en/ on the wholesale domain is the English site.
    assert_eq!(id(Some("opt.example.com"), "/en/"), "s2");
    assert_eq!(id(None, "/"), "s1");

    // Domains in the settings are compared case-insensitively, like Host.
    let sites = [
        SiteConfig::default(),
        SiteConfig {
            id: "b2b".into(),
            domains: vec!["*.Opt.Example.COM".into(), "B2B.example.com".into()],
            ..SiteConfig::default()
        },
    ];
    assert_eq!(resolve(&sites, Some("shop.opt.example.com"), "/"), 1);
    assert_eq!(resolve(&sites, Some("b2b.Example.com"), "/"), 1);
    assert_eq!(resolve(&sites, Some("example.com"), "/"), 0);
}

#[test]
fn template_by_rule() {
    let config = Config::parse(TWO).unwrap();
    let en = &config.sites[1];
    assert_eq!(en.template_for("/en/", &[]), "english");
    assert_eq!(en.template_for("/en/", &params(&[("print", "Y")])), "print");
    assert_eq!(
        en.template_for("/en/", &params(&[("print", "N")])),
        "english"
    );
    let dir = TemplateRule {
        template: "promo".into(),
        sort: 100,
        condition: Condition::Dir,
        value: "/promo/".into(),
    };
    let site = SiteConfig {
        template_rule: vec![dir],
        ..SiteConfig::default()
    };
    assert_eq!(site.template_for("/promo/a/", &[]), "promo");
    assert_eq!(site.template_for("/about/", &[]), "main");
}

#[test]
fn site_problems() {
    let text = "[[site]]\nid = \"s1\"\n[[site]]\nid = \"s1\"\nsite_dir = \"en/\"\n[[site]]\nid = \"S 3\"\ndefault = true\nactive = false\n";
    let problems = Config::parse(text).unwrap().problems();
    let all = problems.join("\n");
    for part in [
        "ID \"s1\" is repeated",
        "site[s1].site_dir",
        "site[S 3].id",
        "default site must be active",
    ] {
        assert!(all.contains(part), "{part}: {all}");
    }
}

#[test]
fn iblock_dir_by_site() {
    let config = Config::parse(TWO).unwrap();
    let dirs = SiteDirs::new(&config.sites);
    let mut header: IblockHeader = toml::from_str("code = \"news\"\nname = \"News\"\n").unwrap();
    assert_eq!(dirs.of(&header), "");
    header.sites = vec!["s2".into(), "s1".into()];
    assert_eq!(dirs.of(&header), "/en");
    header.sites = vec!["zz".into()];
    assert_eq!(dirs.of(&header), "");
}
