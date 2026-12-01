use super::*;

fn item(title: &str, url: &str, children: Vec<MenuItem>) -> MenuItem {
    MenuItem {
        title: title.into(),
        url: url.into(),
        children,
        ..MenuItem::default()
    }
}

fn opts(max_level: usize, per_level: bool) -> MenuOptions<'static> {
    MenuOptions {
        max_level,
        multi: false,
        per_level,
        site_dir: "/",
    }
}

#[test]
fn menu_selects_longest_link() {
    let items = vec![
        item("Home", "/", vec![]),
        item(
            "About <us>",
            "/about/",
            vec![item("Team", "/about/team/", vec![])],
        ),
        item("About the company", "/about/company/", vec![]),
        item("Mail", "mailto:a@example.test", vec![]),
    ];
    let flat = menu_result(&items, "/about/company/x/", &opts(1, false));
    let rows = flat.as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1]["TEXT"], "About &lt;us&gt;");
    let selected: Vec<bool> = rows.iter().map(|r| r["SELECTED"] == true).collect();
    assert_eq!(selected, [false, false, true, false]);
    assert_eq!(rows[1]["IS_PARENT"], false);
    assert_eq!(rows[3]["PERMISSION"], "Z");
    assert_eq!(rows[0]["PARAMS"], json!([]));
    assert!(rows[0].get("CHAIN").is_none());

    // One selection for the whole menu: the parent is cleared, the nested one stays.
    let deep = menu_result(&items, "/about/team/", &opts(2, false));
    let rows = deep.as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[1]["IS_PARENT"], true);
    assert_eq!(rows[2]["DEPTH_LEVEL"], 2);
    assert_eq!(rows[2]["CHAIN"], json!(["About &lt;us&gt;", "Team"]));
    let selected: Vec<bool> = rows.iter().map(|r| r["SELECTED"] == true).collect();
    assert_eq!(selected, [false, false, true, false, false]);

    // By level: both the parent and the nested one.
    let levels = menu_result(&items, "/about/team/", &opts(2, true));
    let selected: Vec<bool> = levels
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["SELECTED"] == true)
        .collect();
    assert_eq!(selected, [false, true, true, false, false]);

    // Nothing longer: the home page is selected.
    let home = menu_result(&items, "/contacts/", &opts(1, false));
    assert_eq!(home[0]["SELECTED"], true);
}

#[test]
fn query_links_and_index_pages() {
    assert!(matches("/about/index.php", "/about/"));
    assert!(matches("/delivery/?city", "/delivery/"));
    assert!(!matches("/delivery/?city=msk", "/delivery/"));
    assert!(!matches("", "/"));
    assert!(external("HTTPS://x.test/"));
    assert!(external("#top"));
    assert!(!external("/a://b"));
}
