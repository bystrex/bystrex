#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The whole 1C exchange (parsing, converter and database write): memory does not grow
//! with the export size (the limit is 100 MB).

use std::io::Read;

use bystrex_1c::convert::{Converter, Records, State};
use bystrex_1c::Parser;
use bystrex_core::CoreError;
use bystrex_db::import::Options;
use bystrex_db::Db;

/// An XML stream: head, `n` repeated parts, tail, with no file on disk.
struct Generated {
    n: u64,
    next: u64,
    item: fn(u64) -> String,
    tail: Option<String>,
    chunk: Vec<u8>,
    pos: usize,
}

impl Generated {
    fn new(head: String, n: u64, item: fn(u64) -> String, tail: &str) -> Self {
        Self {
            n,
            next: 0,
            item,
            tail: Some(tail.to_owned()),
            chunk: head.into_bytes(),
            pos: 0,
        }
    }
}

impl Read for Generated {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.chunk.len() {
            self.pos = 0;
            self.chunk = if self.next < self.n {
                self.next += 1;
                (self.item)(self.next - 1).into_bytes()
            } else {
                self.tail.take().unwrap_or_default().into_bytes()
            };
        }
        let n = (self.chunk.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

const GROUPS: u64 = 100;
const ROOT: &str =
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<КоммерческаяИнформация ВерсияСхемы=\"2.08\">";

fn import_xml(n: u64) -> Generated {
    let groups: String = (0..GROUPS)
        .map(|g| format!("<Группа><Ид>g-{g}</Ид><Наименование>Группа {g}</Наименование></Группа>"))
        .collect();
    let head = format!(
        "{ROOT}<Классификатор><Ид>cls</Ид><Наименование>Классификатор</Наименование>\
         <Группы>{groups}</Группы><Свойства><Свойство><Ид>p-1</Ид><Наименование>Цвет</Наименование>\
         <ТипЗначений>Строка</ТипЗначений></Свойство></Свойства></Классификатор>\
         <Каталог СодержитТолькоИзменения=\"false\"><Ид>cat</Ид><ИдКлассификатора>cls</ИдКлассификатора>\
         <Наименование>Каталог</Наименование><Товары>\n"
    );
    let item = |i: u64| {
        format!(
            "<Товар><Ид>id-{i:012}</Ид><Артикул>A-{i}</Артикул>\
             <Наименование>Товар номер {i} для проверки памяти</Наименование>\
             <Группы><Ид>g-{}</Ид></Группы><Описание>{}</Описание>\
             <ЗначенияСвойств><ЗначенияСвойства><Ид>p-1</Ид><Значение>цвет {}</Значение>\
             </ЗначенияСвойства></ЗначенияСвойств></Товар>\n",
            i % GROUPS,
            "Описание товара. ".repeat(8),
            i % 7
        )
    };
    Generated::new(
        head,
        n,
        item,
        "</Товары></Каталог></КоммерческаяИнформация>\n",
    )
}

fn offers_xml(n: u64) -> Generated {
    let head = format!(
        "{ROOT}<ПакетПредложений СодержитТолькоИзменения=\"false\"><Ид>cat#</Ид>\
         <ИдКаталога>cat</ИдКаталога><ИдКлассификатора>cls</ИдКлассификатора>\
         <Наименование>Предложения</Наименование><ТипыЦен>\
         <ТипЦены><Ид>pt-retail</Ид><Наименование>Розничная</Наименование><Валюта>руб</Валюта></ТипЦены>\
         <ТипЦены><Ид>pt-opt</Ид><Наименование>Оптовая</Наименование><Валюта>руб</Валюта></ТипЦены>\
         </ТипыЦен><Предложения>\n"
    );
    let item = |i: u64| {
        format!(
            "<Предложение><Ид>id-{i:012}</Ид><Наименование>Товар номер {i}</Наименование><Цены>\
             <Цена><ИдТипаЦены>pt-retail</ИдТипаЦены><ЦенаЗаЕдиницу>{}.50</ЦенаЗаЕдиницу><Валюта>руб</Валюта></Цена>\
             <Цена><ИдТипаЦены>pt-opt</ИдТипаЦены><ЦенаЗаЕдиницу>{}</ЦенаЗаЕдиницу><Валюта>руб</Валюта></Цена>\
             </Цены><Количество>{}</Количество></Предложение>\n",
            100 + i % 900,
            90 + i % 800,
            i % 13
        )
    };
    Generated::new(
        head,
        n,
        item,
        "</Предложения></ПакетПредложений></КоммерческаяИнформация>\n",
    )
}

fn rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Imports an export of `n` products with prices and stock into an on-disk database.
/// Returns the memory growth in KB (peak minus start), if visible.
async fn exchange(n: u64) -> Option<u64> {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("data/bystrex.db")).await.unwrap();
    let options = Options {
        catalog: true,
        exchange_codes: true,
    };
    let before = rss_kb();
    let mut peak = before;
    let mut conv = Converter::new(State::default());
    for file in [import_xml(n), offers_xml(n)] {
        let mut seen = 0u64;
        let records = Records::new(Parser::new(file).unwrap(), &mut conv).map(|r| {
            seen += 1;
            if seen.is_multiple_of(50_000) {
                peak = peak.max(rss_kb());
            }
            r.map_err(|e| CoreError::Migrate(e.to_string()))
        });
        let (report, _) =
            bystrex_db::project_import::import_records(&db, dir.path(), records, options)
                .await
                .unwrap();
        assert_eq!(report.errors, Vec::<String>::new());
    }
    peak = peak.max(rss_kb());

    let db = &db;
    let count = |sql: &'static str| async move {
        sqlx::query_scalar::<_, i64>(sql)
            .fetch_one(db.read())
            .await
            .unwrap()
    };
    let n = i64::try_from(n).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM elements").await, n);
    assert_eq!(count("SELECT COUNT(DISTINCT code) FROM elements").await, n);
    assert_eq!(count("SELECT COUNT(*) FROM catalog_prices").await, 2 * n);
    assert_eq!(
        count("SELECT COUNT(*) FROM sections").await,
        i64::try_from(GROUPS).unwrap()
    );
    match (before, peak) {
        (Some(b), Some(p)) => Some(p.saturating_sub(b)),
        _ => None,
    }
}

#[tokio::test]
async fn generated_exchange_lands_in_database() {
    exchange(3_000).await;
}

/// `cargo test --release -p bystrex-admin --test exchange_memory -- --ignored --nocapture`
#[tokio::test]
#[ignore = "slow: 800 thousand products, run in release"]
async fn exchange_500mb_within_memory_limit() {
    // The product count can be reduced for a speed measurement: EXCHANGE_GOODS=20000.
    let n = std::env::var("EXCHANGE_GOODS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(800_000);
    let started = std::time::Instant::now();
    let grown = exchange(n).await;
    eprintln!(
        "{n} products with prices in {:.0} s, memory growth {grown:?} KB",
        started.elapsed().as_secs_f64()
    );
    if let Some(kb) = grown {
        assert!(kb < 100 * 1024, "memory grew by {kb} KB");
    }
}
