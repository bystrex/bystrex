//! What of the site's PHP moves to a plugin as is (the Bitrix-style API layer) and what
//! cannot be migrated mechanically. The API list matches `bystrex-js/src/compat.js`;
//! a test in `bystrex-web` catches any mismatch.

/// PHP call → the same name in the JS plugin.
pub const API: &[(&str, &str)] = &[
    ("AddEventHandler", "AddEventHandler"),
    ("CIBlockElement::GetList", "CIBlockElement.GetList"),
    ("CIBlockElement::GetByID", "CIBlockElement.GetByID"),
    ("CIBlockElement::Delete", "CIBlockElement.Delete"),
    ("new CIBlockElement", "new CIBlockElement()"),
    ("COption::GetOptionString", "COption.GetOptionString"),
    ("COption::GetOptionInt", "COption.GetOptionInt"),
    ("CEvent::Send", "CEvent.Send"),
    ("CEvent::SendImmediate", "CEvent.SendImmediate"),
    ("CModule::IncludeModule", "CModule.IncludeModule"),
    ("CCurrency::GetBaseCurrency", "CCurrency.GetBaseCurrency"),
    (
        "CCurrencyRates::ConvertCurrency",
        "CCurrencyRates.ConvertCurrency",
    ),
    (
        "CCurrencyRates::GetConvertFactor",
        "CCurrencyRates.GetConvertFactor",
    ),
    (
        "CCurrencyRates::GetConvertFactorEx",
        "CCurrencyRates.GetConvertFactorEx",
    ),
    (
        "CCurrencyLang::CurrencyFormat",
        "CCurrencyLang.CurrencyFormat",
    ),
    ("$APPLICATION->ThrowException", "APPLICATION.ThrowException"),
    ("$APPLICATION->GetException", "APPLICATION.GetException"),
    ("$APPLICATION->ResetException", "APPLICATION.ResetException"),
    (
        "Bitrix\\Main\\Loader::includeModule",
        "Bitrix.Main.Loader.includeModule",
    ),
    (
        "Bitrix\\Main\\Mail\\Event::send",
        "Bitrix.Main.Mail.Event.send",
    ),
    (
        "Bitrix\\Main\\EventManager::getInstance",
        "Bitrix.Main.EventManager.getInstance",
    ),
    (
        "Bitrix\\Main\\Config\\Option::get",
        "Bitrix.Main.Config.Option.get",
    ),
    (
        "Bitrix\\Currency\\CurrencyManager::getBaseCurrency",
        "Bitrix.Currency.CurrencyManager.getBaseCurrency",
    ),
];

/// What to replace something that cannot be migrated mechanically with.
pub const SQL: &str = "queries and writes go through `CIBlockElement` and `bystrex.iblock.*`; \
                       the site has no own tables — use an infoblock or module settings";
const FILES: &str = "site code has no file access: data lives in infoblocks and settings, \
                     files in the media library";
const NET: &str = "an outgoing request is a webhook or a module with the \
                   `[permissions] http` permission and `bystrex.http.fetch`";
const PROC: &str =
    "starting processes is not available: a core agent or an external service does the job";
const EVAL: &str = "executing code from a string is not available: rewrite it as explicit code";
const MAIL: &str = "mail is the `CEvent.Send` mail event";

/// PHP functions and classes with no mechanical migration: lowercase name,
/// what it is, what to replace it with.
const BLOCKERS: &[(&str, &str, &str)] = &[
    ("mysql_query", "direct SQL", SQL),
    ("mysqli_query", "direct SQL", SQL),
    ("mysqli_connect", "direct SQL", SQL),
    ("new pdo", "direct SQL", SQL),
    ("fopen", "file operations", FILES),
    ("fwrite", "file operations", FILES),
    ("fread", "file operations", FILES),
    ("file", "file operations", FILES),
    ("file_put_contents", "file operations", FILES),
    ("file_get_contents", "file or network operations", FILES),
    ("readfile", "file operations", FILES),
    ("unlink", "file operations", FILES),
    ("mkdir", "file operations", FILES),
    ("rmdir", "file operations", FILES),
    ("rename", "file operations", FILES),
    ("copy", "file operations", FILES),
    ("scandir", "file operations", FILES),
    ("glob", "file operations", FILES),
    ("opendir", "file operations", FILES),
    ("move_uploaded_file", "file operations", FILES),
    ("curl_init", "network request", NET),
    ("curl_exec", "network request", NET),
    ("fsockopen", "network request", NET),
    ("stream_socket_client", "network request", NET),
    ("new bitrix\\main\\web\\httpclient", "network request", NET),
    ("new chttp", "network request", NET),
    ("new soapclient", "network request", NET),
    ("exec", "starting a process", PROC),
    ("shell_exec", "starting a process", PROC),
    ("system", "starting a process", PROC),
    ("passthru", "starting a process", PROC),
    ("proc_open", "starting a process", PROC),
    ("popen", "starting a process", PROC),
    ("eval", "code from a string", EVAL),
    ("create_function", "code from a string", EVAL),
    ("mail", "sending mail with the mail function", MAIL),
];

/// JS plugin name for a PHP call (`CIBlockElement::GetList`, `new CIBlockElement`).
pub fn js_name(php: &str) -> Option<&'static str> {
    API.iter()
        .find(|(p, _)| p.eq_ignore_ascii_case(php))
        .map(|(_, js)| *js)
}

/// A non-portable place: what it is and what to replace it with.
pub fn blocker(name: &str) -> Option<(&'static str, &'static str)> {
    BLOCKERS
        .iter()
        .find(|(n, _, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, what, instead)| (*what, *instead))
}

/// Whether a class name looks like the Bitrix API: `CIBlock…`, `\Bitrix\…`.
pub fn looks_bitrix(class: &str) -> bool {
    let class = class.trim_start_matches('\\');
    let mut chars = class.chars();
    let classic = chars.next() == Some('C') && chars.next().is_some_and(char::is_uppercase);
    classic
        || class
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("Bitrix\\"))
}
