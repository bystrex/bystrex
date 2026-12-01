use super::*;

fn toks(src: &str) -> Vec<Tok> {
    tokens(src)
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.tok)
        .collect()
}

#[test]
fn html_and_tags() {
    let t = toks("<p><?=$a[\"X\"]?></p>\n<?php echo 1; ?>\nend");
    assert_eq!(t[0], Tok::Html("<p>".into()));
    assert_eq!(t[1], Tok::OpenEcho);
    assert_eq!(t[2], Tok::Var("a".into()));
    assert_eq!(t[5], Tok::Punct("]"));
    assert_eq!(t[6], Tok::Close);
    assert_eq!(t[7], Tok::Html("</p>\n".into()));
    // The newline after `?>` is eaten.
    assert_eq!(t.last(), Some(&Tok::Html("end".into())));
}

#[test]
fn strings() {
    let t = toks("<? 'it\\'s' \"a $b[c] {$d['e']} \\$x\" ?>");
    assert_eq!(t[0], Tok::Str(vec![StrPart::Lit("it's".into())]));
    assert_eq!(
        t[1],
        Tok::Str(vec![
            StrPart::Lit("a ".into()),
            StrPart::Code("$b[c]".into()),
            StrPart::Lit(" ".into()),
            StrPart::Code("$d['e']".into()),
            StrPart::Lit(" $x".into()),
        ])
    );
}

#[test]
fn comments_end_at_close_tag() {
    let t = toks("<? // note ?>x");
    assert_eq!(t, vec![Tok::Close, Tok::Html("x".into())]);
}
