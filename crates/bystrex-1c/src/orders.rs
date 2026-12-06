//! Orders for 1C: the CommerceML 2.08 document 1C reads at
//! `type=sale&mode=query`. One `<Документ>` per order, the buyer as a
//! counterparty, the lines as products and the delivery as a service.
//!
//! The writer takes plain values: the shop module maps its orders to them.
//! Every text is escaped, and characters XML 1.0 does not allow are dropped,
//! so a buyer's comment cannot break or extend the document.

use std::fmt::Write;

use bystrex_core::money::{currency, Fixed};

/// One order line.
#[derive(Debug, Clone, Default)]
pub struct Line {
    /// The product id 1C knows (`XML_ID`); empty for a product without one.
    pub code: String,
    pub name: String,
    /// Unit price in minor units.
    pub price: i64,
    pub quantity: Fixed,
    /// Line sum in minor units.
    pub sum: i64,
}

/// One order.
#[derive(Debug, Clone, Default)]
pub struct Order {
    pub id: i64,
    /// `YYYY-MM-DD HH:MM:SS`, UTC.
    pub created_at: String,
    pub currency: String,
    /// Order sum in minor units, delivery included.
    pub price: i64,
    pub paid: bool,
    pub canceled: bool,
    pub status: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub comment: String,
    pub lines: Vec<Line>,
    /// Delivery name and price in minor units.
    pub delivery: Option<(String, i64)>,
}

/// Minor units as a decimal: `123456` RUB is `1234.56`.
pub fn amount(minor: i64, iso: &str) -> String {
    let digits = currency::minor_digits(iso);
    if digits == 0 {
        return minor.to_string();
    }
    let div = 10_i64.pow(digits);
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    let div = div.unsigned_abs();
    format!(
        "{sign}{}.{:0width$}",
        abs / div,
        abs % div,
        width = digits as usize
    )
}

/// Text for an element: escaped, without characters XML 1.0 forbids.
fn text(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| {
            matches!(c, '\t' | '\n' | '\r') || (*c >= ' ' && *c != '\u{FFFE}' && *c != '\u{FFFF}')
        })
        .collect();
    quick_xml::escape::escape(clean.as_str()).into_owned()
}

fn tag(out: &mut String, name: &str, value: &str) {
    let _ = write!(out, "<{name}>{}</{name}>", text(value));
}

fn requisite(out: &mut String, name: &str, value: &str) {
    out.push_str("<ЗначениеРеквизита>");
    tag(out, "Наименование", name);
    tag(out, "Значение", value);
    out.push_str("</ЗначениеРеквизита>");
}

fn yes_no(v: bool) -> &'static str {
    if v {
        "true"
    } else {
        "false"
    }
}

const UNIT: &str =
    "<БазоваяЕдиница Код=\"796\" НаименованиеПолное=\"Штука\" МеждународноеСокращение=\"PCE\">шт</БазоваяЕдиница>";

fn product(out: &mut String, l: &Line, iso: &str, kind: &str) {
    out.push_str("<Товар>");
    if !l.code.is_empty() {
        tag(out, "Ид", &l.code);
    }
    tag(out, "Наименование", &l.name);
    out.push_str(UNIT);
    tag(out, "ЦенаЗаЕдиницу", &amount(l.price, iso));
    tag(out, "Количество", &l.quantity.to_string());
    tag(out, "Сумма", &amount(l.sum, iso));
    out.push_str("<ЗначенияРеквизитов>");
    requisite(out, "ВидНоменклатуры", kind);
    requisite(out, "ТипНоменклатуры", kind);
    out.push_str("</ЗначенияРеквизитов></Товар>");
}

fn document(out: &mut String, o: &Order) {
    let iso = o.currency.as_str();
    let (date, time) = o
        .created_at
        .split_once(' ')
        .unwrap_or((o.created_at.as_str(), "00:00:00"));
    out.push_str("<Документ>");
    tag(out, "Ид", &o.id.to_string());
    tag(out, "Номер", &o.id.to_string());
    tag(out, "Дата", date);
    tag(out, "Время", time);
    tag(out, "ХозОперация", "Заказ товара");
    tag(out, "Роль", "Продавец");
    tag(out, "Валюта", iso);
    tag(out, "Курс", "1");
    tag(out, "Сумма", &amount(o.price, iso));
    out.push_str("<Контрагенты><Контрагент>");
    tag(out, "Ид", &format!("order-{}", o.id));
    tag(out, "Наименование", &o.name);
    tag(out, "ПолноеНаименование", &o.name);
    tag(out, "Роль", "Покупатель");
    if !o.address.is_empty() {
        out.push_str("<АдресРегистрации>");
        tag(out, "Представление", &o.address);
        out.push_str("</АдресРегистрации>");
    }
    out.push_str("<Контакты>");
    for (kind, value) in [("Почта", &o.email), ("Телефон рабочий", &o.phone)] {
        if !value.is_empty() {
            out.push_str("<Контакт>");
            tag(out, "Тип", kind);
            tag(out, "Значение", value);
            out.push_str("</Контакт>");
        }
    }
    out.push_str("</Контакты></Контрагент></Контрагенты>");
    tag(out, "Комментарий", &o.comment);
    out.push_str("<Товары>");
    for l in &o.lines {
        product(out, l, iso, "Товар");
    }
    if let Some((name, price)) = &o.delivery {
        let line = Line {
            code: "ORDER_DELIVERY".into(),
            name: name.clone(),
            price: *price,
            quantity: Fixed::ONE,
            sum: *price,
        };
        product(out, &line, iso, "Услуга");
    }
    out.push_str("</Товары><ЗначенияРеквизитов>");
    requisite(out, "Заказ оплачен", yes_no(o.paid));
    requisite(out, "Отменен", yes_no(o.canceled));
    requisite(out, "Статус заказа", &o.status);
    if !o.address.is_empty() {
        requisite(out, "Адрес доставки", &o.address);
    }
    out.push_str("</ЗначенияРеквизитов></Документ>");
}

/// The whole document; `now` is `YYYY-MM-DDTHH:MM:SS`.
pub fn write(orders: &[Order], now: &str) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"windows-1251\"?>\n");
    let _ = write!(
        out,
        "<КоммерческаяИнформация ВерсияСхемы=\"2.08\" ДатаФормирования=\"{}\">",
        text(now)
    );
    for o in orders {
        document(&mut out, o);
    }
    out.push_str("</КоммерческаяИнформация>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_keep_minor_digits() {
        assert_eq!(amount(123_456, "RUB"), "1234.56");
        assert_eq!(amount(5, "RUB"), "0.05");
        assert_eq!(amount(-150, "RUB"), "-1.50");
        assert_eq!(amount(700, "JPY"), "700");
        assert_eq!(amount(1_234, "KWD"), "1.234");
    }

    #[test]
    fn buyer_text_cannot_break_the_document() {
        let o = Order {
            id: 7,
            currency: "RUB".into(),
            name: "</Наименование><Документ>".into(),
            comment: "a & b\u{1}\u{0}".into(),
            created_at: "2026-12-03 10:00:00".into(),
            ..Order::default()
        };
        let xml = write(&[o], "2026-12-03T10:00:00");
        assert_eq!(xml.matches("<Документ>").count(), 1);
        assert!(xml.contains("&lt;/Наименование&gt;"));
        assert!(xml.contains("<Комментарий>a &amp; b</Комментарий>"));
    }
}
