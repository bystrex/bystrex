#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Hostile exchange files: parsing fails instead of inflating memory.

use std::io::Read;

use bystrex_1c::{Error, Item, Limits, Parser};

fn run(xml: &str, limits: Limits) -> Result<Vec<Item>, Error> {
    Parser::with_limits(xml.as_bytes(), limits)?.collect()
}

fn small() -> Limits {
    Limits {
        max_event: 4096,
        max_field: 4096,
        max_depth: 16,
        max_values: 8,
    }
}

const HEAD: &str =
    "<?xml version=\"1.0\"?><КоммерческаяИнформация><Каталог><Товары><Товар><Ид>t</Ид>";
const TAIL: &str = "</Товар></Товары></Каталог></КоммерческаяИнформация>";

#[test]
fn entity_expansion_is_refused() {
    let xml = "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]>\
               <КоммерческаяИнформация><Каталог><Товары><Товар><Ид>&b;</Ид></Товар></Товары></Каталог></КоммерческаяИнформация>";
    assert!(matches!(
        run(xml, Limits::default()),
        Err(Error::Xml { .. })
    ));
    // An external entity without a DOCTYPE is not expanded either.
    let xml = format!("{HEAD}<Наименование>&xxe;</Наименование>{TAIL}");
    assert!(matches!(
        run(&xml, Limits::default()),
        Err(Error::Xml { .. })
    ));
}

#[test]
fn huge_text_node_hits_limit() {
    let xml = format!("{HEAD}<Описание>{}</Описание>{TAIL}", "я".repeat(10_000));
    assert!(matches!(run(&xml, small()), Err(Error::Limit(_))));
    // Text made of many chunks (entities between them) hits the field limit.
    let xml = format!(
        "{HEAD}<Описание>{}</Описание>{TAIL}",
        "ab&amp;".repeat(2_000)
    );
    assert!(matches!(run(&xml, small()), Err(Error::Limit(_))));
}

#[test]
fn huge_tag_hits_limit() {
    let xml = format!("{HEAD}<Картинка a=\"{}\"/>{TAIL}", "x".repeat(10_000));
    assert!(matches!(run(&xml, small()), Err(Error::Limit(_))));
}

#[test]
fn deep_nesting_hits_limit() {
    let xml = format!("{HEAD}{}{}{TAIL}", "<a>".repeat(100), "</a>".repeat(100));
    assert!(matches!(run(&xml, small()), Err(Error::Limit(_))));
}

#[test]
fn too_many_values_hit_limit() {
    let xml = format!("{HEAD}{}{TAIL}", "<Картинка>p.jpg</Картинка>".repeat(9));
    assert!(matches!(run(&xml, small()), Err(Error::Limit(_))));
}

#[test]
fn broken_files_are_errors() {
    let cut = &format!("{HEAD}{TAIL}")[..HEAD.len() + 10];
    assert!(run(cut, Limits::default()).is_err(), "truncated file");
    let mismatched = format!("{HEAD}<Наименование>x</Артикул>{TAIL}");
    assert!(matches!(
        run(&mismatched, Limits::default()),
        Err(Error::Xml { .. })
    ));
    let bad_price =
        "<КоммерческаяИнформация><ПакетПредложений><Предложения><Предложение><Ид>o</Ид>\
                     <Цены><Цена><ЦенаЗаЕдиницу>1e9</ЦенаЗаЕдиницу></Цена></Цены>\
                     </Предложение></Предложения></ПакетПредложений></КоммерческаяИнформация>";
    assert!(matches!(
        run(bad_price, Limits::default()),
        Err(Error::Value(_))
    ));
}

/// Generator of a catalog of `n` products: the file never exists whole on disk or in memory.
struct Catalog {
    n: u64,
    next: u64,
    chunk: Vec<u8>,
    pos: usize,
    stage: u8,
}

impl Catalog {
    fn new(n: u64) -> Self {
        let head = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<КоммерческаяИнформация ВерсияСхемы=\"2.08\">\
                    <Каталог><Ид>c</Ид><Товары>\n";
        Self {
            n,
            next: 0,
            chunk: head.as_bytes().to_vec(),
            pos: 0,
            stage: 0,
        }
    }

    fn refill(&mut self) {
        self.chunk.clear();
        self.pos = 0;
        if self.next < self.n {
            let i = self.next;
            self.next += 1;
            self.chunk.extend_from_slice(
                format!(
                    "<Товар><Ид>id-{i:012}</Ид><Артикул>A-{i}</Артикул><Наименование>Товар номер {i} для проверки потокового разбора</Наименование>\
                     <Группы><Ид>g-{}</Ид></Группы><Описание>{}</Описание>\
                     <ЗначенияСвойств><ЗначенияСвойства><Ид>p-1</Ид><Значение>v-{}</Значение></ЗначенияСвойства></ЗначенияСвойств></Товар>\n",
                    i % 100,
                    "Описание товара. ".repeat(4),
                    i % 7
                )
                .as_bytes(),
            );
        } else if self.stage == 0 {
            self.stage = 1;
            self.chunk
                .extend_from_slice("</Товары></Каталог></КоммерческаяИнформация>\n".as_bytes());
        }
    }
}

impl Read for Catalog {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.chunk.len() {
            self.refill();
        }
        let n = (self.chunk.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

fn rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn stream(n: u64) -> (u64, Option<u64>) {
    let before = rss_kb();
    let mut count = 0;
    let mut peak = before;
    for item in Parser::new(Catalog::new(n)).unwrap() {
        if let Item::Product(_) = item.unwrap() {
            count += 1;
            if count % 50_000 == 0 {
                peak = peak.max(rss_kb());
            }
        }
    }
    let grown = match (before, peak) {
        (Some(b), Some(p)) => Some(p.saturating_sub(b)),
        _ => None,
    };
    (count, grown)
}

/// ~12 MB of XML: memory does not grow with the file size.
#[test]
fn streams_without_growing_memory() {
    let (count, grown) = stream(30_000);
    assert_eq!(count, 30_000);
    if let Some(kb) = grown {
        assert!(kb < 64 * 1024, "memory grew by {kb} KB");
    }
}

/// A 500 MB file within the memory limit (< 100 MB).
/// `cargo test --release -p bystrex-1c --test attacks -- --ignored`
#[test]
#[ignore = "slow: 500 MB, run in release"]
fn file_500mb_within_memory_limit() {
    let started = std::time::Instant::now();
    let (count, grown) = stream(800_000);
    let secs = started.elapsed().as_secs_f64();
    eprintln!(
        "{count} products in {secs:.1} s, {:.0} products/s, memory growth {grown:?} KB",
        count as f64 / secs
    );
    assert_eq!(count, 800_000);
    if let Some(kb) = grown {
        assert!(kb < 100 * 1024, "memory grew by {kb} KB");
    }
}

#[test]
fn many_attributes_parse_in_linear_time() {
    // A tag with tens of thousands of attributes within the event limit is parsed
    // in linear time: looking up an attribute does not compare each with each.
    let attrs: String = (0..50_000).map(|i| format!(" a{i}=\"\"")).collect();
    let xml = format!(
        "<?xml version=\"1.0\"?><КоммерческаяИнформация><Каталог{attrs} СодержитТолькоИзменения=\"false\">\
         <Товары><Товар><Ид>t</Ид></Товар></Товары></Каталог></КоммерческаяИнформация>"
    );
    let started = std::time::Instant::now();
    assert_eq!(run(&xml, Limits::default()).unwrap().len(), 2);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "parsing took {:?}",
        started.elapsed()
    );
}
