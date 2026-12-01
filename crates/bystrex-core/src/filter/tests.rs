use serde_json::json;

use super::*;
use crate::schema_file::SchemaFile;

fn schema() -> IblockSchema {
    let file = SchemaFile::parse(
        r#"
[iblock]
code = "vacancies"
name = "Вакансии"

[[property]]
code = "CITY"
name = "Город"
type = "string"
filterable = true

[[property]]
code = "SALARY"
name = "Зарплата"
type = "number"
filterable = true

[[property]]
code = "NOTE"
name = "Заметка"
type = "string"
"#,
    )
    .unwrap();
    IblockSchema {
        header: file.iblock.unwrap(),
        properties: file.properties,
        landings: Vec::new(),
        file: String::new(),
    }
}

#[test]
fn splits_both_formats() {
    let legacy = split_path("/работа/it/filter/city-is-moskva/apply/").unwrap();
    assert_eq!(legacy.base, "/работа/it/");
    assert_eq!(legacy.segments, "city-is-moskva");
    assert!(legacy.legacy);
    let own = split_path("/vacancies/f/city-moskva/salary-1..2/").unwrap();
    assert_eq!(own.base, "/vacancies/");
    assert_eq!(own.segments, "city-moskva/salary-1..2");
    assert!(!own.legacy);
    assert!(split_path("/vacancies/f/").is_none());
    assert!(split_path("/vacancies/it/").is_none());
}

#[test]
fn legacy_and_canonical_give_same_spec() {
    let s = schema();
    let known = |code: &str| match code {
        "CITY" => vec![
            ("kazan".to_owned(), "Казань".to_owned()),
            ("moskva".to_owned(), "Москва".to_owned()),
        ],
        _ => Vec::new(),
    };
    let legacy = LegacyFilter::parse("city-is-москва-or-казань/salary-from-90000-to-200000", &s)
        .resolve(&s, known);
    let own = FilterSpec::parse_canonical("city-kazan,moskva/salary-90000..200000", &s).unwrap();
    assert_eq!(legacy, own);
    assert_eq!(
        own.url("/vacancies/", &s, |_| Vec::new()),
        "/vacancies/f/city-kazan,moskva/salary-90000..200000/"
    );
    // The previous system did not write transliteration: such a value is unknown and skipped.
    assert!(LegacyFilter::parse("city-is-moskva", &s)
        .resolve(&s, known)
        .is_empty());
    // Filter reset, an uppercase code, an unknown property: no conditions.
    for path in ["clear", "CITY-is-москва", "price-base-from-1-to-2"] {
        assert!(
            LegacyFilter::parse(path, &s).resolve(&s, known).is_empty(),
            "{path}"
        );
    }
    // Open ranges, bounds in reverse order.
    let to = LegacyFilter::parse("salary-to-5000", &s).resolve(&s, known);
    assert_eq!(to.segments(&s), "salary-..5000/");
    let both = LegacyFilter::parse("salary-to-5-from-1", &s).resolve(&s, known);
    assert_eq!(both.segments(&s), "salary-1..5/");
}

#[test]
fn rejects_unknown_and_not_filterable() {
    let s = schema();
    assert!(FilterSpec::parse_canonical("note-x", &s).is_err());
    assert!(FilterSpec::parse_canonical("city-Moskva", &s).is_err());
    assert!(FilterSpec::parse_canonical("salary-abc..", &s).is_err());
    assert!(FilterSpec::parse_canonical("city-a/city-b", &s).is_err());
}

#[test]
fn toggle_adds_and_removes_value() {
    let s = schema();
    let spec = FilterSpec::parse_canonical("city-moskva", &s).unwrap();
    assert_eq!(
        spec.toggled("CITY", "kazan").url("/v/", &s, |_| Vec::new()),
        "/v/f/city-kazan,moskva/"
    );
    assert_eq!(
        spec.toggled("CITY", "moskva")
            .url("/v/", &s, |_| Vec::new()),
        "/v/"
    );
}

#[test]
fn keys_from_values() {
    let s = schema();
    let city = &s.properties[0];
    assert_eq!(
        value_keys(city, &json!(["Санкт-Петербург", "Москва", "Москва"])),
        vec![
            ("sankt-peterburg".to_owned(), "Санкт-Петербург".to_owned()),
            ("moskva".to_owned(), "Москва".to_owned())
        ]
    );
    assert_eq!(number_values(&json!(["12,5", 3])), vec![12.5, 3.0]);
    assert_eq!(format_num(90000.0), "90000");
}

#[test]
fn spec_from_form_query() {
    let s = schema();
    let spec = FilterSpec::from_query(
        "page=2&f.city=moskva&f.CITY=kazan&f.salary.from=90000&f.salary.to=",
        &s,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        spec.url("/v/", &s, |_| Vec::new()),
        "/v/f/city-kazan,moskva/salary-90000../"
    );
    assert!(FilterSpec::from_query("page=2&utm=x", &s).is_none());
    assert!(FilterSpec::from_query("f.nope=1", &s).unwrap().is_err());
    // An empty form is an empty selection: the list address.
    let empty = FilterSpec::from_query("f.city=&f.salary.from=", &s)
        .unwrap()
        .unwrap();
    assert!(empty.is_empty());
}
