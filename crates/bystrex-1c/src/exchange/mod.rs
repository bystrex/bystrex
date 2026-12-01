//! The `/bitrix/admin/1c_exchange.php` protocol: replies, file names, exchange directory.
//! There is no database or HTTP here: the admin handler builds the state machine
//! from these parts and stores its steps in the database.

mod unzip;

pub use unzip::{unzip, UnzipLimits};

/// First line of the reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Success,
    Progress,
    Failure,
    /// No status line: the `init` reply is `zip=yes\nfile_limit=…`.
    Raw,
}

/// Reply to 1C: a status and the lines after it. There is no trailing newline
/// unless the last line has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: Status,
    pub text: String,
}

impl Reply {
    pub fn new(status: Status, text: impl Into<String>) -> Self {
        Self {
            status,
            text: text.into(),
        }
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self::new(Status::Success, text)
    }

    pub fn progress(text: impl Into<String>) -> Self {
        Self::new(Status::Progress, text)
    }

    pub fn failure(text: impl Into<String>) -> Self {
        Self::new(Status::Failure, text)
    }

    pub fn raw(text: impl Into<String>) -> Self {
        Self::new(Status::Raw, text)
    }

    /// The whole reply text: `success\n…`.
    pub fn render(&self) -> String {
        let head = match self.status {
            Status::Success => "success",
            Status::Progress => "progress",
            Status::Failure => "failure",
            Status::Raw => return self.text.clone(),
        };
        format!("{head}\n{}", self.text)
    }

    /// Body in windows-1251, as 1C parses it. Characters outside the encoding
    /// become `&#…;` references, as with the WHATWG standard encoder.
    pub fn body(&self) -> Vec<u8> {
        let text = self.render();
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode(&text);
        bytes.into_owned()
    }
}

/// Reply content type.
pub const CONTENT_TYPE: &str = "text/html; charset=windows-1251";

/// Protocol reply texts.
pub mod text {
    pub const UNKNOWN_TYPE: &str = "Unknown command type.";
    pub const UNKNOWN_COMMAND: &str = "Unknown command.";
    pub const BAD_SOURCE: &str =
        "Request source check failed. Update the exchange module or disable the check in the component settings.";
    pub const BAD_AUTH: &str = "Authorization failed. Wrong user name or password.";
    pub const NO_RIGHTS: &str =
        "You have no permission to import the catalog. Check the import component settings.";
    pub const NO_MODULE: &str = "The Information blocks module is not installed.";
    pub const INIT_FAILED: &str = "Temporary folder initialization failed.";
    pub const READ_FAILED: &str = "HTTP data read error.";
    pub const UNZIP_DONE: &str = "Archive unpacked.";
    pub const UNZIP_FAILED: &str = "Archive unpacking failed.";
    pub const IMPORT_DONE: &str = "Import completed successfully.";
    pub const OPEN_FAILED: &str = "Import file open error.";
    pub const DEACTIVATE_DONE: &str = "Element deactivation completed.";
    pub const DEACTIVATE_FAILED: &str = "Element deactivation failed.";
    pub const COMPLETE: &str = "Finishing the import";
    /// Beyond the original system: the exchange directory does not grow without limit.
    pub const TOO_BIG: &str = "The exchange folder size limit is exceeded.";
    pub const SAME_PRICE_TYPES: &str =
        "The export has prices with the same name. The exchange cannot continue.";

    pub fn write_failed(name: &str) -> String {
        format!("Error writing file {name}.")
    }
}

/// Extensions the exchange directory accepts: export files, archives,
/// product pictures and documents. Scripts, HTML and SVG are not accepted.
const EXTENSIONS: &[&str] = &[
    "xml", "zip", "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "pdf", "doc", "docx",
    "xls", "xlsx", "odt", "ods", "txt", "csv", "rtf",
];

/// A checked file name in the exchange directory: `import_files/ab/c.jpg`.
///
/// The name arrives already decoded from the URL. The `/tmp/` and
/// `upload/1c/webdata` prefixes are stripped, `\` becomes `/`. Only Latin letters,
/// digits and `._-/` are allowed, with no `..`, hidden files or empty parts, and an
/// extension from the list. Anything else is `None`: the protocol replies "Unknown command.".
pub fn filename(raw: &str) -> Option<String> {
    let name = raw.replace('\\', "/");
    let name = name.strip_prefix("/tmp/").unwrap_or(&name);
    let name = name.strip_prefix("upload/1c/webdata").unwrap_or(name);
    let name = name.trim_matches('/');
    if name.is_empty() || name.len() > 255 {
        return None;
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'))
    {
        return None;
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.len() > 8 || parts.iter().any(|p| p.is_empty() || p.starts_with('.')) {
        return None;
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    EXTENSIONS.contains(&ext.as_str()).then(|| name.to_owned())
}

/// An export file: XML parsed by the `import` step.
pub fn is_xml(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".xml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_windows_1251_without_trailing_newline() {
        let reply = Reply::failure(text::BAD_AUTH);
        assert_eq!(
            reply.render(),
            "failure\nAuthorization failed. Wrong user name or password."
        );
        let body = reply.body();
        assert!(body.starts_with(b"failure\n"));
        assert!(!body.ends_with(b"\n"));
        // 1C reads replies in windows-1251: Cyrillic "О" is one byte 0xCE.
        assert_eq!(Reply::failure("О").body()[8], 0xCE);
        assert_eq!(Reply::success("").body(), b"success\n");
    }

    #[test]
    fn filenames() {
        for (raw, ok) in [
            ("import.xml", "import.xml"),
            ("/tmp/offers0_1.xml", "offers0_1.xml"),
            ("upload/1c/webdata/import.xml", "import.xml"),
            ("import_files\\ab\\c-1.JPG", "import_files/ab/c-1.JPG"),
            ("/goods.zip/", "goods.zip"),
        ] {
            assert_eq!(filename(raw).as_deref(), Some(ok), "{raw}");
        }
        for bad in [
            "../../index.php",
            "a.php",
            "../x.xml",
            "a/../../x.xml",
            "%2e%2e/x.xml",
            "x.phtml",
            "x.php5",
            ".htaccess",
            "import_files/.user.ini",
            "x.xml.php",
            "page.html",
            "pic.svg",
            "noext",
            "a//b.xml",
            "файл.xml",
            "a b.xml",
            "x.xml\0.jpg",
            "",
            "/",
        ] {
            assert_eq!(filename(bad), None, "{bad}");
        }
        assert_eq!(filename(&format!("{}.xml", "a".repeat(300))), None);
        assert_eq!(filename("a/b/c/d/e/f/g/h/i/x.xml"), None);
    }
}
