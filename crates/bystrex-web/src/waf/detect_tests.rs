use super::*;

fn kinds(value: &str) -> Vec<Kind> {
    scan(value)
}

#[test]
fn sql_injections_are_found() {
    for attack in [
        "1 union select password from users",
        "1 UNION ALL SELECT 1,2,3",
        "1/**/union/**/select/**/1",
        "' or '1'='1",
        "admin' OR 1=1 -- ",
        "5 or 1=1",
        "x\" || \"a\"=\"a",
        "admin'--",
        "1; drop table users",
        "1;DELETE FROM users",
        "1 and sleep(5)",
        "1 AND BENCHMARK (1000000, md5(1))",
        "'; waitfor delay '0:0:5'--",
        "1 into outfile '/tmp/x'",
        "select * from information_schema.tables",
    ] {
        assert_eq!(kinds(attack), [Kind::Sql], "{attack}");
    }
}

#[test]
fn xss_is_found() {
    for attack in [
        "<script>alert(1)</script>",
        "<ScRiPt src=//evil.example/x.js>",
        "<img src=x onerror=alert(1)>",
        "<svg/onload=alert(1)>",
        "<a href=\"javascript:alert(1)\">x</a>",
        "java\tscript:alert(1)",
        "<iframe src=//evil.example>",
        "&lt;script&gt;alert(1)&lt;/script&gt;",
        "&#60;img src=x onerror=alert(1)&#62;",
        "javascript&colon;alert(1)",
        "<div style=\"width: expression(alert(1))\">",
        "data:text/html;base64,PHNjcmlwdD4=",
    ] {
        assert!(kinds(attack).contains(&Kind::Xss), "{attack}");
    }
}

#[test]
fn path_and_php_are_found() {
    for attack in [
        "../../etc/passwd",
        "..\\..\\windows\\win.ini",
        "php://filter/convert.base64-encode/resource=index",
        "phar://upload/x.jpg",
        "file:///etc/passwd",
        "<?php system($_GET['c']); ?>",
        "<?= `id` ?>",
        "image.php\0.jpg",
    ] {
        assert_eq!(kinds(attack), [Kind::Php], "{attack}");
    }
}

#[test]
fn ordinary_text_passes() {
    for text in [
        "",
        "iPhone-15_pro",
        "John Smith",
        "Hi! How do I order 2 or 3 items?",
        "Select the size you need and add it to the cart",
        "Rock and roll, 1 or 2 times a week",
        "Tom & Jerry; Laurel & Hardy",
        "Price: 1,500 USD (discounted)",
        "https://example.ru/catalog/?sort=price&order=asc",
        "user@example.ru",
        "<b>bold</b> and <i>italic</i>, <a href=\"https://example.com\">link</a>",
        "It's a beautiful day, isn't it?",
        "Chapter 1... Chapter 2",
        "/catalog/phones/",
        "Description: union of two sets; select one",
        "a=b; c=d",
        "&amp; &quot; &#169; &nbsp;",
        "8 (800) 555-35-35",
        "1 Main St., apt. 1/2",
    ] {
        assert!(kinds(text).is_empty(), "{text}: {:?}", kinds(text));
        assert_eq!(neutralize(text), text);
    }
}

#[test]
fn neutralized_values_are_safe_and_readable() {
    assert_eq!(neutralize("1 union select 1"), "1 union sel ect 1");
    assert_eq!(
        neutralize("<script>alert(1)</script>"),
        "<scr ipt>alert(1)</scr ipt>"
    );
    assert_eq!(
        neutralize("<img src=x onerror=alert(1)>"),
        "<img src=x on error=alert(1)>"
    );
    assert_eq!(neutralize("../../etc/passwd"), ". ./. ./etc/passwd");
    assert_eq!(neutralize("javascript:alert(1)"), "javascript :alert(1)");
    assert_eq!(neutralize("image.php\0.jpg"), "image.php .jpg");
    assert_eq!(neutralize("&lt;script&gt;"), "<scr ipt>");
    for attack in [
        "' or '1'='1",
        "1; drop table users",
        "java\tscript:alert(1)",
        "php://filter/resource=x",
        "<?php echo 1; ?>",
        "1/**/union/**/select/**/1",
    ] {
        let safe = neutralize(attack);
        assert!(scan(&safe).is_empty(), "{attack} → {safe}");
        assert!(!safe.is_empty(), "{attack}");
    }
}

#[test]
fn long_values_are_checked_in_linear_time() {
    let started = std::time::Instant::now();
    for chunk in ["<a ", "/*", "'", "1 ", "&#", "..", "<"] {
        let value = chunk.repeat(20_000);
        let _ = scan(&value);
        let _ = neutralize(&value);
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
