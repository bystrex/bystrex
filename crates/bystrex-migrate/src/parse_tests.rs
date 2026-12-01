use super::parse;
use crate::ast::{Expr, Kind, Stmt};

fn kinds(src: &str) -> Vec<Kind> {
    parse(src)
        .unwrap_or_default()
        .into_iter()
        .map(|s: Stmt| s.kind)
        .collect()
}

fn idx(base: Expr, key: &str) -> Expr {
    Expr::Index(Box::new(base), Some(Box::new(Expr::Str(key.into()))))
}

fn var(name: &str) -> Expr {
    Expr::Var(name.into())
}

#[test]
fn alt_syntax_if_and_foreach() {
    let k = kinds(
        "<?foreach($arResult[\"ITEMS\"] as $arItem):?><?if($arItem[\"NAME\"]):?>\
         <b><?=$arItem[\"NAME\"]?></b><?elseif($x <> ''):?>-<?else:?>?<?endif?><?endforeach;?>",
    );
    let [Kind::Foreach {
        subject,
        key,
        value,
        body,
    }] = k.as_slice()
    else {
        panic!("{k:?}");
    };
    assert_eq!(subject, &idx(var("arResult"), "ITEMS"));
    assert_eq!(key, &None);
    assert_eq!(value, "arItem");
    let [Stmt {
        kind: Kind::If(branches, Some(otherwise)),
        ..
    }] = body.as_slice()
    else {
        panic!("{body:?}");
    };
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].1.len(), 3);
    assert_eq!(otherwise[0].kind, Kind::Html("?".into()));
}

#[test]
fn braces_across_tags_inside_alt_foreach() {
    let k = kinds(
        "<?foreach($a as $k=>$v):?><?if ($v)\n{\n?>yes<?\n}\nelse\n{\n?>no<?\n}?><?endforeach;\
         foreach($b as $w):?>.<?endforeach;if($c) {?>c<?}?>end",
    );
    assert_eq!(k.len(), 4, "{k:?}");
    let Kind::Foreach { key, body, .. } = &k[0] else {
        panic!("{k:?}");
    };
    assert_eq!(key.as_deref(), Some("k"));
    assert!(matches!(&body[0].kind, Kind::If(b, Some(_)) if b.len() == 1));
    assert!(matches!(&k[1], Kind::Foreach { .. }));
    assert!(matches!(&k[2], Kind::If(..)));
    assert_eq!(k[3], Kind::Html("end".into()));
}

#[test]
fn precedence() {
    let k = kinds("<?=!$a || $b && $c == 'x' . $d?>");
    let Kind::Echo(items) = &k[0] else {
        panic!("{k:?}");
    };
    let Expr::Binary("||", left, right) = &items[0] else {
        panic!("{items:?}");
    };
    assert!(matches!(**left, Expr::Unary("!", _)));
    let Expr::Binary("&&", _, cmp) = &**right else {
        panic!("{right:?}");
    };
    assert!(matches!(&**cmp, Expr::Binary("==", _, cat) if matches!(**cat, Expr::Binary(".", ..))));
}

#[test]
fn calls_arrays_and_interpolation() {
    let k = kinds(
        "<?$APPLICATION->IncludeComponent(\"bitrix:main.share\", \"\", array(\"A\" => $x['~B']), $component);\
         echo GetMessage(\"P_\".$code), \"a $b[c]\";?>",
    );
    let Kind::Expr(Expr::Method(_, name, args)) = &k[0] else {
        panic!("{k:?}");
    };
    assert_eq!(name, "IncludeComponent");
    assert!(matches!(&args[2], Expr::Array(items) if items.len() == 1));
    let Kind::Echo(items) = &k[1] else {
        panic!("{k:?}");
    };
    assert!(matches!(&items[0], Expr::Call(n, _) if n == "GetMessage"));
    let Expr::Interp(parts) = &items[1] else {
        panic!("{items:?}");
    };
    assert_eq!(parts[1], crate::ast::Part::Expr(idx(var("b"), "c")));
}

#[test]
fn unknown_is_kept_and_parsing_continues() {
    let k = kinds("<?for($i=3;$i>0;$i--){ echo $i; }?>x<?=new Foo()?>y<?while(1):?>");
    assert_eq!(k[0], Kind::Unknown);
    assert_eq!(k[1], Kind::Html("x".into()));
    assert_eq!(k[2], Kind::Unknown);
    assert_eq!(k[3], Kind::Html("y".into()));
    let stmts = parse("<?for($i=0;$i<3;$i++){ echo $i; }?>").unwrap_or_default();
    assert!(stmts[0].src.starts_with("for("), "{}", stmts[0].src);
}

#[test]
fn guard_and_comments() {
    let k = kinds(
        "<?if(!defined(\"B_PROLOG_INCLUDED\") || B_PROLOG_INCLUDED!==true)die();?>\n\
         <?\n/** @var array $arParams */\n$this->setFrameMode(true);\n?>\n<div>",
    );
    assert!(matches!(&k[0], Kind::If(b, None) if b[0].1.len() == 1));
    assert!(matches!(&k[1], Kind::Expr(Expr::Method(_, m, _)) if m == "setFrameMode"));
    assert_eq!(k[2], Kind::Html("<div>".into()));
}
