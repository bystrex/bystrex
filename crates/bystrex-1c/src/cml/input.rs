//! Parser input: encoding detection and a cap on the size of one XML event.

use std::io::{self, BufRead, BufReader, Cursor, Read};

use encoding_rs::{Encoding, UTF_8};
use encoding_rs_io::{DecodeReaderBytes, DecodeReaderBytesBuilder};

/// How many bytes at the start of the file are scanned for `encoding="…"`.
const SNIFF: usize = 1024;

pub(crate) type Decoded<R> =
    Bounded<BufReader<DecodeReaderBytes<io::Chain<Cursor<Vec<u8>>, R>, Vec<u8>>>>;

/// Re-encodes the stream to UTF-8 by the byte order mark or the XML declaration.
pub(crate) fn decode<R: Read>(mut src: R, max_event: usize) -> io::Result<Decoded<R>> {
    let mut head = Vec::with_capacity(SNIFF);
    (&mut src).take(SNIFF as u64).read_to_end(&mut head)?;
    let encoding = declared(&head).unwrap_or(UTF_8);
    let decoder = DecodeReaderBytesBuilder::new()
        .encoding(Some(encoding))
        .bom_override(true)
        .build(Cursor::new(head).chain(src));
    Ok(Bounded {
        inner: BufReader::with_capacity(64 * 1024, decoder),
        used: 0,
        cap: max_event,
    })
}

/// Encoding from `<?xml … encoding="windows-1251"?>`.
fn declared(head: &[u8]) -> Option<&'static Encoding> {
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(head.get(..end)?).ok()?;
    let rest = &decl[decl.find("encoding")? + "encoding".len()..];
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let label = rest[1..].split(quote).next()?;
    Encoding::for_label(label.trim().as_bytes())
}

/// A stream that fails if one XML event is longer than `cap` bytes,
/// so a huge text node cannot inflate the parser buffer.
pub(crate) struct Bounded<R> {
    inner: R,
    used: usize,
    cap: usize,
}

impl<R> Bounded<R> {
    pub(crate) fn reset(&mut self) {
        self.used = 0;
    }
}

impl<R: BufRead> Read for Bounded<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let buf = self.fill_buf()?;
        let n = buf.len().min(out.len());
        out[..n].copy_from_slice(&buf[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for Bounded<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.used > self.cap {
            return Err(io::Error::new(io::ErrorKind::InvalidData, LIMIT_MESSAGE));
        }
        self.inner.fill_buf()
    }

    fn consume(&mut self, n: usize) {
        self.used = self.used.saturating_add(n);
        self.inner.consume(n);
    }
}

pub(crate) const LIMIT_MESSAGE: &str = "XML element too long";

#[cfg(test)]
mod tests {
    use super::declared;

    #[test]
    fn reads_declared_encoding() {
        let enc = declared(b"<?xml version=\"1.0\" encoding=\"windows-1251\"?><a/>");
        assert_eq!(enc.map(|e| e.name()), Some("windows-1251"));
        let enc = declared(b"<?xml version='1.0' encoding = 'UTF-8' ?>");
        assert_eq!(enc.map(|e| e.name()), Some("UTF-8"));
        assert!(declared(b"<?xml version=\"1.0\"?>").is_none());
        assert!(declared(b"<a encoding=\"koi8-r\"/>").is_none());
    }
}
