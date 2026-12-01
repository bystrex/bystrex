//! XML event parser: keeps only the current record in memory.

use std::collections::VecDeque;
use std::io::Read;

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::fields::{Cur, Sub};
use super::input::{decode, Decoded, LIMIT_MESSAGE};
use super::{Group, Header, Item};
use crate::Error;

/// Parsing limits: protection against files that inflate memory.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Length of one XML event in bytes (a tag or a chunk of text).
    pub max_event: usize,
    /// Text length of one field.
    pub max_field: usize,
    pub max_depth: usize,
    /// Values in one record list: pictures, prices, properties.
    pub max_values: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_event: 8 << 20,
            max_field: 8 << 20,
            max_depth: 64,
            max_values: 100_000,
        }
    }
}

struct Open<T> {
    value: T,
    depth: usize,
}

struct OpenGroup {
    group: Group,
    depth: usize,
    emitted: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum HeaderKind {
    Classifier,
    Catalog,
    Offers,
}

struct OpenHeader {
    header: Header,
    kind: HeaderKind,
    depth: usize,
    emitted: bool,
}

/// Streaming parser of an exchange file. Yields [`Item`]s one at a time.
pub struct Parser<R: Read> {
    xml: Reader<Decoded<R>>,
    buf: Vec<u8>,
    path: Vec<String>,
    text: String,
    queue: VecDeque<Item>,
    groups: Vec<OpenGroup>,
    header: Option<OpenHeader>,
    cur: Option<Open<Cur>>,
    sub: Option<Open<Sub>>,
    pub(super) limits: Limits,
    done: bool,
}

impl<R: Read> Parser<R> {
    pub fn new(src: R) -> Result<Self, Error> {
        Self::with_limits(src, Limits::default())
    }

    pub fn with_limits(src: R, limits: Limits) -> Result<Self, Error> {
        let xml = Reader::from_reader(decode(src, limits.max_event)?);
        Ok(Self {
            xml,
            buf: Vec::with_capacity(4096),
            path: Vec::new(),
            text: String::new(),
            queue: VecDeque::new(),
            groups: Vec::new(),
            header: None,
            cur: None,
            sub: None,
            limits,
            done: false,
        })
    }

    /// The next record, or `None` at the end of the file.
    pub fn next_item(&mut self) -> Result<Option<Item>, Error> {
        loop {
            if let Some(item) = self.queue.pop_front() {
                return Ok(Some(item));
            }
            if self.done {
                return Ok(None);
            }
            self.step()?;
        }
    }

    fn step(&mut self) -> Result<(), Error> {
        self.xml.get_mut().reset();
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        let event = match self.xml.read_event_into(&mut buf) {
            Ok(event) => event,
            Err(e) => return Err(self.xml_error(e)),
        };
        match event {
            Event::Start(e) => self.start(&e)?,
            Event::Empty(e) => {
                self.start(&e)?;
                self.end()?;
            }
            Event::End(_) => self.end()?,
            Event::Text(t) => self.push_text(&t.xml10_content())?,
            Event::CData(t) => self.push_text(&t.xml10_content())?,
            Event::GeneralRef(r) => {
                let c = match r.resolve_char_ref() {
                    Ok(Some(c)) => c,
                    _ => match &*r {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => return Err(self.error("unknown entity".to_owned())),
                    },
                };
                self.push_text(c.encode_utf8(&mut [0; 4]))?;
            }
            Event::DocType(_) => return Err(self.error("DOCTYPE is not allowed".to_owned())),
            Event::Eof => {
                if !self.path.is_empty() {
                    return Err(self.error("file is truncated".to_owned()));
                }
                self.done = true;
            }
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
        }
        self.buf = buf;
        Ok(())
    }

    fn start(&mut self, e: &BytesStart<'_>) -> Result<(), Error> {
        if self.path.len() >= self.limits.max_depth {
            return Err(Error::Limit("XML nesting too deep".to_owned()));
        }
        let name = e.local_name().into_inner().to_owned();
        let pos = self.xml.buffer_position();
        let bad = |message: String| Error::Xml { pos, message };
        let attr = |key: &str| -> Result<Option<String>, Error> {
            match e.try_get_attribute(key) {
                Ok(Some(a)) => match a.normalized_value(XmlVersion::Implicit1_0) {
                    Ok(v) => Ok(Some(v.trim().to_owned())),
                    Err(err) => Err(bad(err.to_string())),
                },
                Ok(None) => Ok(None),
                Err(err) => Err(bad(err.to_string())),
            }
        };
        let depth = self.path.len();
        if depth == 0 && name != "КоммерческаяИнформация" {
            return Err(bad(format!(
                "root \"{name}\" instead of КоммерческаяИнформация"
            )));
        }
        let parent = self.path.last().map(String::as_str).unwrap_or("");
        let grand = depth
            .checked_sub(2)
            .and_then(|i| self.path.get(i))
            .map(String::as_str)
            .unwrap_or("");
        match (name.as_str(), parent) {
            (
                "Классификатор" | "Каталог" | "ПакетПредложений" | "ИзмененияПакетаПредложений",
                "КоммерческаяИнформация",
            ) => {
                let only = attr("СодержитТолькоИзменения")?;
                self.header = Some(OpenHeader {
                    header: Header {
                        only_changes: only.as_deref().is_some_and(is_true)
                            || name == "ИзмененияПакетаПредложений",
                        ..Header::default()
                    },
                    kind: match name.as_str() {
                        "Классификатор" => HeaderKind::Classifier,
                        "Каталог" => HeaderKind::Catalog,
                        _ => HeaderKind::Offers,
                    },
                    depth,
                    emitted: false,
                });
            }
            ("Товары" | "Предложения" | "ТипыЦен" | "Склады" | "Группы" | "Свойства", _)
                if self.header.as_ref().is_some_and(|h| h.depth + 1 == depth) =>
            {
                self.emit_header();
            }
            ("Группа", "Группы") if grand == "Классификатор" || grand == "Группа" =>
            {
                let parent = self.groups.last().map(|g| g.group.id.clone());
                self.groups.push(OpenGroup {
                    group: Group {
                        parent,
                        ..Group::default()
                    },
                    depth,
                    emitted: false,
                });
            }
            ("Группы", "Группа") if self.groups.last().is_some_and(|g| g.depth + 1 == depth) =>
            {
                self.emit_group();
            }
            _ => match self.cur.as_mut() {
                None => {
                    if let Some(cur) = Cur::open(&name, parent, &attr)? {
                        self.cur = Some(Open { value: cur, depth });
                    }
                }
                Some(cur) if self.sub.is_none() => {
                    if let Some(sub) = Sub::open(&name, parent, &cur.value) {
                        self.sub = Some(Open { value: sub, depth });
                    } else {
                        cur.value
                            .attrs(&name, parent, &attr, self.limits.max_values)?;
                    }
                }
                Some(_) => {}
            },
        }
        self.path.push(name);
        self.text.clear();
        Ok(())
    }

    fn end(&mut self) -> Result<(), Error> {
        let Some(name) = self.path.pop() else {
            return Err(self.error("unexpected closing tag".to_owned()));
        };
        let depth = self.path.len();
        let value = std::mem::take(&mut self.text);
        let value = value.trim();
        let parent = self.path.last().map(String::as_str).unwrap_or("");
        let max = self.limits.max_values;
        if let Some(sub) = self.sub.as_mut() {
            if sub.depth == depth {
                let sub = self.sub.take().map(|s| s.value);
                if let (Some(sub), Some(cur)) = (sub, self.cur.as_mut()) {
                    cur.value.attach(&name, sub, max)?;
                }
            } else if sub.depth + 1 == depth {
                sub.value.field(&name, value, max)?;
            }
            return Ok(());
        }
        if let Some(cur) = self.cur.as_mut() {
            if cur.depth == depth {
                if let Some(cur) = self.cur.take() {
                    self.queue.push_back(cur.value.finish());
                }
            } else {
                cur.value
                    .field(&name, parent, depth - cur.depth, value, max)?;
            }
            return Ok(());
        }
        if let Some(top) = self.groups.last_mut() {
            if top.depth == depth {
                self.emit_group();
                self.groups.pop();
                return Ok(());
            }
            if top.depth + 1 == depth {
                match name.as_str() {
                    "Ид" => top.group.id = value.to_owned(),
                    "Наименование" => top.group.name = value.to_owned(),
                    "Описание" => top.group.description = value.to_owned(),
                    "ПометкаУдаления" => top.group.deleted |= is_true(value),
                    "Статус" => top.group.deleted |= value == "Удален",
                    _ => {}
                }
                return Ok(());
            }
        }
        if let Some(h) = self.header.as_mut() {
            if h.depth == depth {
                self.emit_header();
                self.header = None;
            } else if h.depth + 1 == depth && !h.emitted {
                let v = value.to_owned();
                match name.as_str() {
                    "Ид" => h.header.id = v,
                    "Наименование" => h.header.name = v,
                    "ИдКлассификатора" => h.header.classifier_id = v,
                    "ИдКаталога" => h.header.catalog_id = v,
                    "СодержитТолькоИзменения" => {
                        h.header.only_changes |= is_true(&v)
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn emit_header(&mut self) {
        if let Some(h) = self.header.as_mut().filter(|h| !h.emitted) {
            h.emitted = true;
            let header = h.header.clone();
            self.queue.push_back(match h.kind {
                HeaderKind::Classifier => Item::Classifier(header),
                HeaderKind::Catalog => Item::Catalog(header),
                HeaderKind::Offers => Item::Offers(header),
            });
        }
    }

    fn emit_group(&mut self) {
        if let Some(top) = self.groups.last_mut().filter(|g| !g.emitted) {
            top.emitted = true;
            self.queue.push_back(Item::Group(top.group.clone()));
        }
    }

    fn push_text(&mut self, s: &str) -> Result<(), Error> {
        if self.text.len() + s.len() > self.limits.max_field {
            return Err(Error::Limit(format!(
                "value too long in <{}>",
                self.path.last().map(String::as_str).unwrap_or("")
            )));
        }
        self.text.push_str(s);
        Ok(())
    }

    fn error(&self, message: String) -> Error {
        Error::Xml {
            pos: self.xml.buffer_position(),
            message,
        }
    }

    fn xml_error(&self, e: quick_xml::Error) -> Error {
        let message = e.to_string();
        if message.contains(LIMIT_MESSAGE) {
            return Error::Limit(LIMIT_MESSAGE.to_owned());
        }
        self.error(message)
    }
}

impl<R: Read> Iterator for Parser<R> {
    type Item = Result<Item, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.next_item() {
            Ok(item) => item.map(Ok),
            Err(e) => {
                self.done = true;
                self.queue.clear();
                Some(Err(e))
            }
        }
    }
}

/// `true`, `да` or a number greater than zero.
pub(super) fn is_true(v: &str) -> bool {
    let v = v.trim().to_lowercase();
    v == "true" || v == "да" || v.parse::<u64>().is_ok_and(|n| n > 0)
}
