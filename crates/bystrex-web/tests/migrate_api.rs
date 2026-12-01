#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The `bystrex migrate plugin` API table matches the Bitrix layer in the sandbox:
//! every name the draft promises as "present" is a function in the plugin.

use std::sync::Arc;

use bystrex_core::config::ModulesConfig;
use bystrex_js::{Limits, NoHost};
use bystrex_migrate::plugin_api::API;

#[test]
fn every_converted_name_exists_in_sandbox() {
    let mut src = String::from("const missing = [];\n");
    for (php, js) in API {
        let expr = js.trim_start_matches("new ").trim_end_matches("()");
        src.push_str(&format!(
            "try {{ if (typeof {expr} !== \"function\") missing.push({php:?}); }} \
             catch (e) {{ missing.push({php:?}); }}\n"
        ));
    }
    src.push_str("if (missing.length) throw new Error(\"missing: \" + missing.join(\", \"));\n");
    let loaded = bystrex_js::load_source(
        "migrate_api.js",
        &src,
        &ModulesConfig::default(),
        Arc::new(NoHost),
        Limits::default(),
    );
    if let Err(error) = loaded {
        panic!("{}", error.message);
    }
}
