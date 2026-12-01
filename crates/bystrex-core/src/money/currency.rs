//! Currency codes in 1C files: `руб`, `RUB`, `643` are the same currency.

/// ISO 4217 letter code for a currency designation from CommerceML. An unknown
/// three-letter ASCII designation is accepted as a code; anything else gives `None`.
pub fn iso(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('.').to_lowercase();
    let code = match s.as_str() {
        "руб" | "р" | "₽" | "rub" | "rur" | "643" | "810" => "RUB",
        "usd" | "$" | "840" | "дол" | "долл" => "USD",
        "eur" | "€" | "978" | "евро" => "EUR",
        "byn" | "933" | "бел. руб" | "бел.руб" => "BYN",
        "kzt" | "398" | "тенге" | "тнг" | "₸" => "KZT",
        "uah" | "980" | "грн" | "₴" => "UAH",
        "cny" | "156" | "юань" | "¥" => "CNY",
        other if other.len() == 3 && other.bytes().all(|b| b.is_ascii_lowercase()) => {
            return Some(other.to_ascii_uppercase())
        }
        _ => return None,
    };
    Some(code.to_owned())
}

/// Number of minor unit digits per ISO 4217.
pub fn minor_digits(iso: &str) -> u32 {
    match iso {
        "JPY" | "KRW" | "VND" | "CLP" | "ISK" | "UGX" | "PYG" => 0,
        "KWD" | "BHD" | "OMR" | "JOD" | "TND" | "LYD" | "IQD" => 3,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn maps_1c_currency_names() {
        for raw in ["руб", "руб.", "RUB", "643", " Руб "] {
            assert_eq!(super::iso(raw).as_deref(), Some("RUB"), "{raw}");
        }
        assert_eq!(super::iso("usd").as_deref(), Some("USD"));
        assert_eq!(super::iso("gel").as_deref(), Some("GEL"));
        assert_eq!(super::iso("рубль<script>"), None);
        assert_eq!(super::iso(""), None);
        assert_eq!(super::minor_digits("JPY"), 0);
        assert_eq!(super::minor_digits("RUB"), 2);
    }
}
