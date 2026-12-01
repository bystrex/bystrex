#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Currencies in site code: `CCurrency`, `CCurrencyRates`, `CCurrencyLang`
//! calculate in the core and are available only with "Catalog" enabled.

mod common;

use bystrex_db::catalog::{self, currency};
use bystrex_web::Mode;
use common::{get, TestSite};

const PLUGIN: &str = r#"bystrex.on("before:page.render", (ctx) => {
  try {
    const parts = [
      CCurrency.GetBaseCurrency(),
      CCurrencyRates.ConvertCurrency(100, "USD", "CNY", "05.11.2026"),
      CCurrencyRates.ConvertCurrency("1000,00", "RUB", "USD", "2026-11-05"),
      CCurrencyRates.GetConvertFactorEx("USD", "CNY", "2026-11-05"),
      CCurrencyRates.ConvertCurrency(5, "XXX", "RUB"),
      CCurrencyRates.ConvertCurrency("1e5", "USD", "RUB"),
      CCurrencyLang.CurrencyFormat(1234.5, "RUB"),
      CCurrencyLang.CurrencyFormat(1234.5, "USD", false),
      CCurrencyLang.CurrencyFormat(1, "<b>"),
      Bitrix.Currency.CurrencyManager.getBaseCurrency(),
    ];
    ctx.seo.title = "currencies:" + parts.join("|");
  } catch (e) {
    ctx.seo.title = "currencies:error " + e.message;
  }
});"#;

async fn site(catalog_on: bool) -> TestSite {
    let site = TestSite::new().await;
    if catalog_on {
        let toml = std::fs::read_to_string(site.root().join("bystrex.toml")).unwrap();
        site.write(
            "bystrex.toml",
            &toml.replacen("catalog = false", "catalog = true", 1),
        );
    }
    catalog::ensure(&site.db).await.unwrap();
    for code in ["USD", "CNY"] {
        assert!(currency::add(&site.db, code, 2).await.unwrap());
    }
    assert!(!currency::add(&site.db, "usd", 2).await.unwrap());
    let add = |c, n, r| currency::add_rate(&site.db, c, "2026-11-01", n, r);
    add("USD", 1, "90.50").await.unwrap().unwrap();
    add("CNY", 10, "125.00").await.unwrap().unwrap();
    std::fs::create_dir_all(site.root().join("local/php_interface")).unwrap();
    site.write("local/php_interface/currency.js", PLUGIN);
    site
}

async fn title(site: &TestSite) -> String {
    let state = site.state(Mode::Serve).await;
    assert!(
        state.plugin_errors().is_empty(),
        "{:?}",
        state.plugin_errors()
    );
    // The render handler is time-limited: under the load of parallel
    // tests the page comes out without it. The result is checked, not the time.
    let mut body = get(&state, "/").await.body;
    for _ in 0..10 {
        if body.contains("<title>currencies:") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        body = get(&state, "/").await.body;
    }
    let start = body.find("<title>currencies:").expect(&body) + "<title>currencies:".len();
    let end = start + body[start..].find("</title>").unwrap();
    body[start..end].to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn site_code_converts_and_formats_prices() {
    let site = site(true).await;
    let parts: Vec<String> = title(&site).await.split('|').map(str::to_owned).collect();
    assert_eq!(
        parts,
        [
            "RUB",
            "724",
            "11.0497",
            "7.24",
            // No currency or the amount is not a number: 0, as in the previous system.
            "0",
            "0",
            "1 234,50 ₽",
            "1,234.50",
            // An unknown currency (and markup instead of a code) gives an empty string.
            "",
            "RUB",
        ],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn currency_api_needs_catalog_module() {
    let site = site(false).await;
    let title = title(&site).await;
    assert!(title.starts_with("error"), "{title}");
    assert!(title.contains("Catalog"), "{title}");
}
