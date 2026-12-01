use super::*;

fn audit() -> AuditRecord {
    serde_json::from_value(serde_json::json!({
        "modules": [{"id": "iblock", "version": "24.0.0"}, {"id": "sale"},
                    {"id": "acme.delivery"}, {"id": "perfmon"}, {"id": "zzz"}],
        "templates": [{"id": "main", "name": "Main", "path": "/local/templates/main"}],
        "assignments": [{"template": "promo", "condition": "CSite::InDir('/promo/')", "sort": 1},
                        {"template": "main", "condition": ""}],
        "events": [
            {"module": "iblock", "event": "OnBeforeIBlockElementUpdate",
             "handler": "Handlers::check", "file": "/local/php_interface/init.php", "line": 12},
            {"module": "main", "event": "OnPageStart", "handler": "x"}],
        "components": [{"name": "acme:catalog.top", "path": "/local/components/acme/catalog.top"}],
        "rewrites": [
            {"condition": "#^/news/([0-9]+)/#", "rule": "ID=$1", "path": "/news/detail.php"},
            {"condition": "#^/catalog/#", "component": "bitrix:catalog", "path": "/catalog/index.php", "sort": 100}],
        "menu_ext": ["/catalog/.left.menu_ext.php", "/x`\n## Hack/.top.menu_ext.php"]
    }))
    .unwrap()
}

#[test]
fn checklist_maps_modules_and_events() {
    let text = {
        let a = audit();
        checklist(&a, &crate::migrate_assign::preview(&a.assignments))
    };
    assert!(
        text.contains("- [x] `iblock` 24.0.0 — infoblocks"),
        "{text}"
    );
    assert!(
        text.contains("- [ ] `sale` — the \"Shop\" module"),
        "{text}"
    );
    assert!(text.contains("- [ ] `acme.delivery` — a third-party module"));
    assert!(text.contains("- [x] `perfmon` — not needed"));
    assert!(text.contains("- [ ] `zzz` — Bystrex has no equivalent"));
    assert!(text.contains(
        "`iblock`:`OnBeforeIBlockElementUpdate` → `Handlers::check` \
         (/local/php_interface/init.php:12) — port to a plugin, Bystrex event \
         `before:element.save`"
    ));
    assert!(text.contains("`OnPageStart` → `x` — Bystrex has no equivalent"));
    assert!(text.contains("- [ ] `main` \"Main\" in `/local/templates/main`"));
    assert!(text.contains(
        "- [ ] `promo` with condition `CSite::InDir('/promo/')` — move the template to \
         `local/templates/promo/` and add the rule \
         `{ template = \"promo\", condition = \"dir\", value = \"/promo/\", sort = 1 }`"
    ));
    assert!(!text.contains("`main` with condition"));
    assert!(text.contains("- [ ] `acme:catalog.top` in `/local/components/acme/catalog.top`"));
    assert!(text.contains("- [ ] `#^/news/([0-9]+)/#` → `/news/detail.php?ID=$1` — own rule"));
    assert!(text.contains(
        "- [x] `#^/catalog/#` → `/catalog/index.php` (`bitrix:catalog`) — the component addresses"
    ));
    assert!(text.contains("### Menu extensions"), "{text}");
    assert!(
        text.contains("- [ ] `/catalog/.left.menu_ext.php`"),
        "{text}"
    );
    // A line break and a backtick in the path do not break the markup.
    assert!(
        text.contains("- [ ] `/x  ## Hack/.top.menu_ext.php`"),
        "{text}"
    );
    assert!(!text.contains("\n## Hack"), "{text}");
}

#[test]
fn hostile_strings_stay_on_one_line() {
    let mut a = AuditRecord::default();
    a.modules.push(AuditModule {
        id: "x`\n## Hack\n<script>".into(),
        version: Some("1\r\n- [x] everything migrated".into()),
    });
    a.components.push(AuditComponent {
        name: "a".repeat(10_000),
        path: None,
    });
    for i in 0..(MAX_ITEMS + 3) {
        a.templates.push(AuditTemplate {
            id: format!("t{i}"),
            name: None,
            path: None,
        });
    }
    let text = checklist(&a, &crate::migrate_assign::preview(&a.assignments));
    assert!(!text.contains("\n## Hack"), "{text}");
    assert!(!text.contains("\n- [x] everything"), "{text}");
    assert!(text.lines().all(|l| l.chars().count() < 600));
    assert!(text.contains("- … and 3 more"));
}
