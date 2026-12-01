use super::*;
use serde_json::json;

fn render(template: &str, props: &Value) -> String {
    let data = SeoData {
        this: SeoEntity {
            name: "Bosch drill",
            code: "drel-bosch",
            ..SeoEntity::default()
        },
        parent: Some(SeoEntity {
            name: "Tools",
            code: "tools",
            ..SeoEntity::default()
        }),
        iblock: SeoEntity {
            name: "Catalog",
            ..SeoEntity::default()
        },
        sections: vec!["Tools"],
        props: props.as_object(),
    };
    SeoTemplate::parse(template).render(&data)
}

#[test]
fn renders_fields_and_functions() {
    let props = json!({"BRAND": "Bosch", "power": [750, 500, 750]});
    assert_eq!(
        render("{=this.Name} — buy in {=parent.Name}", &props),
        "Bosch drill — buy in Tools"
    );
    assert_eq!(render("{=lower this.Name}", &props), "bosch drill");
    assert_eq!(render("{=upper {=this.property.brand}}", &props), "BOSCH");
    assert_eq!(
        render("{=concat this.Name parent.Name \" / \"}", &props),
        "Bosch drill / Tools"
    );
    assert_eq!(render("{=max this.property.power} W", &props), "750 W");
    assert_eq!(render("{=min this.property.power}", &props), "500");
    assert_eq!(render("{=distinct this.property.power}", &props), "750 500");
    assert_eq!(render("{=translit this.Name}", &props), "Boschdrill");
    assert_eq!(render("{=this.Name}/t-", &props), "Bosch-drill");
    assert_eq!(render("{=this.Name}/l", &props), "bosch drill");
}

#[test]
fn mistakes_render_empty_and_are_reported() {
    let props = json!({});
    for (template, rendered) in [
        ("{=this.catalog.price.BASE}!", "!"),
        ("{=this.Name", "Bosch drill"),
        ("{= this.Name}", ""),
        ("{=nope this.Name}", ""),
    ] {
        let t = SeoTemplate::parse(template);
        assert_eq!(render(template, &props), rendered, "{template}");
        assert!(!t.problems().is_empty(), "{template}");
    }
    assert!(SeoTemplate::parse("{=this.Name} {=parent.Code}")
        .problems()
        .is_empty());
}

#[test]
fn lists_property_codes() {
    let t = SeoTemplate::parse("{=concat this.property.BRAND {=lower this.property.Color} \" \"}");
    assert_eq!(t.property_codes(), vec!["BRAND", "Color"]);
}
