#![allow(clippy::unwrap_used)]
use super::*;

fn assignment(template: &str, condition: &str, sort: i64) -> AuditAssignment {
    AuditAssignment {
        template: template.into(),
        condition: condition.into(),
        sort: Some(sort),
    }
}

#[test]
fn form_conditions_are_recognized() {
    let dir = Some((Condition::Dir, "/promo/".to_owned()));
    assert_eq!(parse("CSite::InDir('/promo/')"), dir);
    assert_eq!(parse(" csite::indir( \"/promo/\" ) ; "), dir);
    assert_eq!(
        parse("$_GET['print']=='Y'"),
        Some((Condition::Param, "print=Y".to_owned()))
    );
    assert_eq!(
        parse("$_GET[\"lang\"] == \"en\""),
        Some((Condition::Param, "lang=en".to_owned()))
    );
    assert_eq!(
        parse("isset($_GET['print'])"),
        Some((Condition::Param, "print".to_owned()))
    );
}

/// Attacks and "almost" conditions: anything but the whole form is not migrated.
#[test]
fn other_php_is_not_guessed() {
    for c in [
        "CSite::InDir('/promo/') && $USER->IsAdmin()",
        "CSite::InDir('/promo/') || CSite::InDir('/sale/')",
        "CSite::InDir('/pro\\'mo/')",
        "CSite::InDir('/a\"b/')",
        "CSite::InDir('promo/')",
        "CSite::InDir('/a b/')",
        "CSite::InDir('/$dir/')",
        "CSite::InDir('/a/\n[server]\nbind=\"0.0.0.0:80\"')",
        "CSite::InGroup(array(1))",
        "$_GET['x']=='y' or eval($_GET['c'])",
        "$_GET['x\"]=1#']=='y'",
        "$_GET['a=b']=='y'",
        "$_GET['x']=='`rm`'",
        "$_POST['x']=='y'",
        "$_GET['x']!='y'",
        "",
    ] {
        assert_eq!(parse(c), None, "{c}");
    }
    let long = format!("CSite::InDir('/{}/')", "a".repeat(300));
    assert_eq!(parse(&long), None);
}

#[test]
fn plan_follows_bitrix_order() {
    let mut site = sites::SiteConfig::default();
    let list = [
        assignment("main", "", 100),
        assignment("landing", "CSite::InDir('/promo/')", 1),
        assignment("print", "$_GET['print']=='Y'", 2),
        assignment("nope", "CSite::InDir('/nope/')", 3),
        assignment("../x", "CSite::InDir('/x/')", 4),
        assignment("group", "CSite::InGroup(array(2))", 5),
        assignment("never", "CSite::InDir('/never/')", 200),
    ];
    let result = plan(&mut site, &list, |t| t != "nope");
    let statuses: Vec<_> = result.iter().map(|a| a.status.clone()).collect();
    assert_eq!(
        statuses,
        [
            Status::Added,
            Status::Added,
            Status::NoTemplate,
            Status::Manual,
            Status::Manual,
            Status::Main,
            Status::Unreachable
        ]
    );
    assert_eq!(site.template_rule.len(), 2);
    assert_eq!(site.template_for("/promo/a/", &[]), "landing");
    let print = [("print".to_owned(), "Y".to_owned())];
    assert_eq!(site.template_for("/", &print), "print");
    assert_eq!(site.template_for("/never/", &[]), "main");

    // A repeated migration duplicates nothing.
    let again = plan(&mut site, &list, |_| true);
    assert_eq!(again[0].status, Status::Present);
    assert_eq!(site.template_rule.len(), 3, "nope now exists");
}

#[test]
fn fallback_template_becomes_main_only_if_free() {
    let list = [assignment("furniture", "", 1)];
    let mut site = sites::SiteConfig::default();
    assert_eq!(plan(&mut site, &list, |_| true)[0].status, Status::MainSet);
    assert_eq!(site.template(), "furniture");

    let mut site = sites::SiteConfig {
        template: Some("own".into()),
        ..Default::default()
    };
    assert_eq!(
        plan(&mut site, &list, |_| true)[0].status,
        Status::MainDiffers("own".into())
    );
    assert_eq!(site.template(), "own");

    let mut site = sites::SiteConfig::default();
    assert_eq!(
        plan(&mut site, &list, |_| false)[0].status,
        Status::NoTemplate
    );
    assert_eq!(site.template, None);
}

#[test]
fn checklist_lines_are_single_markdown_lines() {
    let list = [
        assignment("landing", "CSite::InDir('/promo/')", 1),
        assignment("x", "evil()`\n# Heading", 2),
    ];
    let mut out = String::new();
    section(&mut out, &preview(&list));
    assert!(
        out.contains(
            "- [ ] `landing` with condition `CSite::InDir('/promo/')` — move the template to \
         `local/templates/landing/` and add the rule \
         `{ template = \"landing\", condition = \"dir\", value = \"/promo/\", sort = 1 }`"
        ),
        "{out}"
    );
    assert!(
        out.contains("- [ ] `x` with condition `evil()  # Heading` — the condition is not migrated automatically"),
        "{out}"
    );
    assert!(!out.contains("\n# Heading"), "{out}");
}
