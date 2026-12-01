use super::*;

#[test]
fn query_is_rewritten_only_where_needed() {
    let mut scan = Scan::new(Action::Filter);
    let query = "PAGEN_1=2&q=1+union+select+1&sessid=abc&utm=%3Cscript%3E";
    let new = scan.urlencoded("GET", query).unwrap();
    assert_eq!(
        new,
        "PAGEN_1=2&q=1%20union%20sel%20ect%201&sessid=abc&utm=%3Cscr%20ipt%3E"
    );
    assert_eq!(scan.sessid.as_deref(), Some("abc"));
    let names: Vec<_> = scan
        .hits
        .iter()
        .map(|h| (h.kind, h.name.as_str()))
        .collect();
    assert_eq!(names, [(Kind::Sql, "GET[q]"), (Kind::Xss, "GET[utm]")]);

    let mut clean = Scan::new(Action::Filter);
    assert_eq!(
        clean.urlencoded("GET", "a=1&b=%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"),
        None
    );
    assert!(clean.hits.is_empty());
}

#[test]
fn clear_and_keep() {
    let mut clear = Scan::new(Action::Clear);
    assert_eq!(
        clear.urlencoded("POST", "a=1&b=..%2F..%2Fetc").unwrap(),
        "a=1&b="
    );
    let mut keep = Scan::new(Action::Keep);
    assert_eq!(keep.urlencoded("POST", "b=..%2F..%2Fetc"), None);
    assert_eq!(keep.hits.len(), 1);
}

#[test]
fn keys_are_checked_too() {
    let mut scan = Scan::new(Action::Filter);
    let new = scan.urlencoded("GET", "%3Cscript%3E=1").unwrap();
    assert_eq!(new, "%3Cscr%20ipt%3E=1");
}

#[test]
fn cookies() {
    let mut scan = Scan::new(Action::Filter);
    let header = "BYSTREX_ADMIN=Zx9_-; theme=%27%20or%20%271%27%3D%271";
    let new = scan.cookies(header).unwrap();
    assert_eq!(
        new,
        "BYSTREX_ADMIN=Zx9_-; theme=%27%20o%20r%20%271%27%3D%271"
    );
    assert_eq!(scan.hits[0].name, "COOKIE[theme]");
}

#[test]
fn json_strings_and_keys() {
    let mut scan = Scan::new(Action::Filter);
    let body = br#"{"name":"<img src=x onerror=alert(1)>","n":5,"tags":["ok","1;drop table t"]}"#;
    let new: Value = serde_json::from_slice(&scan.json(body).unwrap()).unwrap();
    assert_eq!(new["name"], "<img src=x on error=alert(1)>");
    assert_eq!(new["tags"][1], "1;dr op table t");
    assert_eq!(new["n"], 5);
    assert_eq!(scan.hits[1].name, "JSON[tags][1]");
    assert_eq!(Scan::new(Action::Filter).json(b"{\"a\":\"b\"}"), None);
    assert_eq!(Scan::new(Action::Filter).json(b"not json <script>"), None);
}

#[test]
fn multipart_text_fields_only() {
    let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"sessid\"\r\n\r\nabc\r\n\
--XyZ\r\nContent-Disposition: form-data; name=\"NAME\"\r\n\r\n<script>x</script>\r\n\
--XyZ\r\nContent-Disposition: form-data; name=\"FILE\"; filename=\"a.txt\"\r\n\
Content-Type: text/plain\r\n\r\n<script>file</script>\r\n--XyZ--\r\n";
    let mut scan = Scan::new(Action::Filter);
    let new = scan.multipart(body, "XyZ").unwrap();
    let text = String::from_utf8(new).unwrap();
    assert!(
        text.contains("\r\n\r\n<scr ipt>x</scr ipt>\r\n--XyZ"),
        "{text}"
    );
    assert!(text.contains("<script>file</script>"), "{text}");
    assert!(text.ends_with("--XyZ--\r\n"));
    assert_eq!(scan.sessid.as_deref(), Some("abc"));
    assert_eq!(scan.hits.len(), 1);
    assert_eq!(
        boundary("multipart/form-data; boundary=\"XyZ\"").as_deref(),
        Some("XyZ")
    );
}
