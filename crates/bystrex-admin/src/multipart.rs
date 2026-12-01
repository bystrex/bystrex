//! Parsing `multipart/form-data` (RFC 7578) for file uploads in the admin.
//! The body is already read whole and size-limited by the router layer.

/// An uploaded file.
#[derive(Debug, Clone)]
pub struct Upload {
    pub field: String,
    pub filename: String,
    pub data: Vec<u8>,
}

/// Boundary from `Content-Type: multipart/form-data; boundary=…`.
pub fn boundary(content_type: &str) -> Option<String> {
    let (kind, rest) = content_type.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    rest.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.eq_ignore_ascii_case("boundary")
            .then(|| v.trim_matches('"').to_owned())
            .filter(|b| !b.is_empty())
    })
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

/// A `Content-Disposition` header parameter: `name="…"`, `filename="…"`.
fn param(header: &str, key: &str) -> Option<String> {
    header.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().trim_matches('"').to_owned())
    })
}

/// Text fields and files. Parts without a name and empty file inputs are skipped.
pub fn parse(body: &[u8], boundary: &str) -> (Vec<(String, String)>, Vec<Upload>) {
    let mut fields = Vec::new();
    let mut files = Vec::new();
    let delimiter = format!("--{boundary}").into_bytes();
    let next = format!("\r\n--{boundary}").into_bytes();
    let Some(mut at) = find(body, &delimiter, 0).map(|p| p + delimiter.len()) else {
        return (fields, files);
    };
    loop {
        if body.get(at..at + 2) != Some(b"\r\n") {
            break; // `--` after the boundary is the end of the body.
        }
        let head_start = at + 2;
        let Some(head_end) = find(body, b"\r\n\r\n", head_start) else {
            break;
        };
        let Some(end) = find(body, &next, head_end + 4) else {
            break;
        };
        let head = String::from_utf8_lossy(&body[head_start..head_end]);
        let disposition = head
            .split("\r\n")
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-disposition")
                    .then(|| value.trim().to_owned())
            })
            .unwrap_or_default();
        let data = &body[head_end + 4..end];
        if let Some(name) = param(&disposition, "name") {
            match param(&disposition, "filename") {
                Some(filename) if !filename.is_empty() => files.push(Upload {
                    field: name,
                    filename,
                    data: data.to_vec(),
                }),
                Some(_) => {}
                None => fields.push((name, String::from_utf8_lossy(data).into_owned())),
            }
        }
        at = end + next.len();
    }
    (fields, files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_and_files() {
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"sessid\"\r\n\r\nabc\r\n\
--XyZ\r\nContent-Disposition: form-data; name=\"FILE\"; filename=\"a b.png\"\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\n\x00\r\n\
--XyZ\r\nContent-Disposition: form-data; name=\"FILE\"; filename=\"\"\r\n\r\n\r\n--XyZ--\r\n";
        assert_eq!(
            boundary("multipart/form-data; boundary=XyZ").as_deref(),
            Some("XyZ")
        );
        assert_eq!(boundary("application/x-www-form-urlencoded"), None);
        let (fields, files) = parse(body, "XyZ");
        assert_eq!(fields, [("sessid".to_owned(), "abc".to_owned())]);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].filename, "a b.png");
        assert_eq!(files[0].data, b"\x89PNG\r\n\x00");
    }
}
