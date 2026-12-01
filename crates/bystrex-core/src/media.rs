//! Media library: which files are accepted and how they are named on disk.
//! The type is determined by extension and checked against the content signature:
//! an image that is actually HTML or a script is not accepted. SVG and HTML are not
//! accepted at all, since the browser executes them.

use crate::translit::slug;

/// Media library folder in `data/upload/` (address `/upload/medialibrary/…`).
pub const DIR: &str = "medialibrary";
/// The largest file size.
pub const MAX_SIZE: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Document,
    Archive,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Archive => "archive",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Document => "Document",
            Self::Archive => "Archive",
        }
    }
}

/// File start signature.
#[derive(Clone, Copy)]
enum Magic {
    /// Bytes from the start of the file.
    Starts(&'static [u8]),
    /// `RIFF....<form>`.
    Riff(&'static [u8; 4]),
    /// `....ftyp`: MP4 and related formats.
    Ftyp,
    /// Any content, if it is UTF-8 text.
    Text,
    /// MP3: an ID3 tag or a frame.
    Mp3,
}

const ZIP: Magic = Magic::Starts(b"PK\x03\x04");
const OLE: Magic = Magic::Starts(b"\xD0\xCF\x11\xE0");

/// Extension, MIME type, kind and signature.
const TYPES: &[(&str, &str, Kind, Magic)] = &[
    (
        "jpg",
        "image/jpeg",
        Kind::Image,
        Magic::Starts(b"\xFF\xD8\xFF"),
    ),
    (
        "jpeg",
        "image/jpeg",
        Kind::Image,
        Magic::Starts(b"\xFF\xD8\xFF"),
    ),
    (
        "png",
        "image/png",
        Kind::Image,
        Magic::Starts(b"\x89PNG\r\n\x1a\n"),
    ),
    ("gif", "image/gif", Kind::Image, Magic::Starts(b"GIF8")),
    ("webp", "image/webp", Kind::Image, Magic::Riff(b"WEBP")),
    ("mp4", "video/mp4", Kind::Video, Magic::Ftyp),
    (
        "webm",
        "video/webm",
        Kind::Video,
        Magic::Starts(b"\x1A\x45\xDF\xA3"),
    ),
    ("mp3", "audio/mpeg", Kind::Audio, Magic::Mp3),
    ("wav", "audio/wav", Kind::Audio, Magic::Riff(b"WAVE")),
    (
        "pdf",
        "application/pdf",
        Kind::Document,
        Magic::Starts(b"%PDF-"),
    ),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Kind::Document,
        ZIP,
    ),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Kind::Document,
        ZIP,
    ),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Kind::Document,
        ZIP,
    ),
    (
        "odt",
        "application/vnd.oasis.opendocument.text",
        Kind::Document,
        ZIP,
    ),
    (
        "ods",
        "application/vnd.oasis.opendocument.spreadsheet",
        Kind::Document,
        ZIP,
    ),
    ("doc", "application/msword", Kind::Document, OLE),
    ("xls", "application/vnd.ms-excel", Kind::Document, OLE),
    ("txt", "text/plain", Kind::Document, Magic::Text),
    ("csv", "text/csv", Kind::Document, Magic::Text),
    ("zip", "application/zip", Kind::Archive, ZIP),
];

/// MIME type by file name extension; unknown gives `application/octet-stream`.
pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    TYPES
        .iter()
        .find(|t| Some(t.0) == ext.as_deref())
        .map_or("application/octet-stream", |t| t.1)
}

/// Media library file kind by MIME type.
pub fn kind_for(mime: &str) -> &'static str {
    let kind = if mime.starts_with("image/") {
        Kind::Image
    } else if mime.starts_with("video/") {
        Kind::Video
    } else if mime.starts_with("audio/") {
        Kind::Audio
    } else if TYPES.iter().any(|t| t.1 == mime && t.2 == Kind::Archive) {
        Kind::Archive
    } else {
        Kind::Document
    };
    kind.as_str()
}

/// An accepted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub ext: &'static str,
    pub mime: &'static str,
    pub kind: Kind,
    /// Image width and height, if they could be read.
    pub size: Option<(u32, u32)>,
}

/// Extensions the media library accepts, comma-separated.
pub fn allowed() -> String {
    TYPES.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")
}

fn matches(magic: Magic, data: &[u8]) -> bool {
    match magic {
        Magic::Starts(head) => data.starts_with(head),
        Magic::Riff(form) => data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == form,
        Magic::Ftyp => data.len() >= 8 && &data[4..8] == b"ftyp",
        Magic::Text => std::str::from_utf8(data).is_ok(),
        Magic::Mp3 => {
            data.starts_with(b"ID3")
                || (data.len() >= 2 && data[0] == 0xFF && data[1] & 0xE0 == 0xE0)
        }
    }
}

/// Checks a file by name and content.
pub fn check(filename: &str, data: &[u8]) -> Result<Checked, String> {
    if data.is_empty() {
        return Err(format!("\"{filename}\": empty file"));
    }
    if data.len() > MAX_SIZE {
        return Err(format!(
            "\"{filename}\": larger than {} MB",
            MAX_SIZE / 1024 / 1024
        ));
    }
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let Some(&(ext, mime, kind, magic)) = TYPES.iter().find(|t| t.0 == ext) else {
        return Err(format!(
            "\"{filename}\": the type is not accepted; allowed: {}",
            allowed()
        ));
    };
    if !matches(magic, data) {
        return Err(format!(
            "\"{filename}\": the content does not look like a .{ext} file"
        ));
    }
    let size = (kind == Kind::Image).then(|| dimensions(data)).flatten();
    Ok(Checked {
        ext,
        mime,
        kind,
        size,
    })
}

fn be16(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([
        *d.get(at)?,
        *d.get(at + 1)?,
    ])))
}

fn le16(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([
        *d.get(at)?,
        *d.get(at + 1)?,
    ])))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn le24(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *d.get(at)?,
        *d.get(at + 1)?,
        *d.get(at + 2)?,
        0,
    ]))
}

/// Width and height of PNG, GIF, JPEG, WebP from the header.
pub fn dimensions(d: &[u8]) -> Option<(u32, u32)> {
    if d.starts_with(b"\x89PNG") {
        return Some((be32(d, 16)?, be32(d, 20)?));
    }
    if d.starts_with(b"GIF8") {
        return Some((le16(d, 6)?, le16(d, 8)?));
    }
    if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") {
        return match d.get(12..16)? {
            b"VP8X" => Some((le24(d, 24)? + 1, le24(d, 27)? + 1)),
            b"VP8 " => Some((le16(d, 26)? & 0x3FFF, le16(d, 28)? & 0x3FFF)),
            b"VP8L" => {
                let bits = u32::from_le_bytes(d.get(21..25)?.try_into().ok()?);
                Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        };
    }
    if d.starts_with(b"\xFF\xD8") {
        // JPEG markers up to the SOF0–SOF15 frame (except DHT, JPG, DAC).
        let mut at = 2;
        while at + 9 < d.len() {
            if d[at] != 0xFF {
                return None;
            }
            let marker = d[at + 1];
            let len = usize::try_from(be16(d, at + 2)?).ok()?;
            if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                return Some((be16(d, at + 7)?, be16(d, at + 5)?));
            }
            at += 2 + len;
        }
    }
    None
}

/// File name on disk: ASCII letters, digits, `-` and `_`, with a checked extension.
pub fn disk_name(filename: &str, ext: &str) -> String {
    let stem = filename.rsplit_once('.').map_or(filename, |(s, _)| s);
    let stem = slug(stem);
    let stem: String = stem.trim_matches(['-', '_']).chars().take(80).collect();
    let stem = if stem.is_empty() { "file".into() } else { stem };
    format!("{stem}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        d.extend(w.to_be_bytes());
        d.extend(h.to_be_bytes());
        d.extend([8, 6, 0, 0, 0]);
        d
    }

    #[test]
    fn accepts_by_content() {
        let ok = check("Фото.PNG", &png(640, 480)).unwrap();
        assert_eq!(
            (ok.ext, ok.kind, ok.size),
            ("png", Kind::Image, Some((640, 480)))
        );
        assert!(check("x.png", b"<html><script>")
            .unwrap_err()
            .contains("does not look like"));
        assert!(check("x.svg", b"<svg/>")
            .unwrap_err()
            .contains("not accepted"));
        assert!(check("x.html", b"<p>").is_err());
        assert!(check("x.txt", b"").is_err());
        assert!(check("notes.txt", "hello".as_bytes()).is_ok());
        assert!(check("a.pdf", b"%PDF-1.7 ...").is_ok());
        let gif = b"GIF89a\x20\x00\x10\x00rest";
        assert_eq!(dimensions(gif), Some((32, 16)));
        let jpeg = b"\xFF\xD8\xFF\xE0\x00\x04ab\xFF\xC0\x00\x11\x08\x00\x64\x00\xC8\x03rest";
        assert_eq!(dimensions(jpeg), Some((200, 100)));
    }

    #[test]
    fn disk_names() {
        assert_eq!(disk_name("Наш офис.JPG", "jpg"), "nash-ofis.jpg");
        assert_eq!(disk_name("../../etc/passwd.png", "png"), "etc-passwd.png");
        assert_eq!(disk_name(".png", "png"), "file.png");
    }
}
