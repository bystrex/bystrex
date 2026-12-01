//! Translating synthetic templates.

use super::template;

fn jinja(src: &str) -> String {
    let done = template(src).unwrap_or_else(|e| panic!("{e}"));
    assert!(done.notes.is_empty(), "{:?}\n{}", done.notes, done.jinja);
    done.jinja
}

#[test]
fn guard_comments_and_frame_mode_vanish() {
    let out = jinja(
        "<?if(!defined(\"B_PROLOG_INCLUDED\")||B_PROLOG_INCLUDED!==true)die();?>\n<?\n\
         /** @var array $arResult */\n$this->setFrameMode(true);\n?>\n<div class=\"x\">\n",
    );
    assert_eq!(out, "<div class=\"x\">\n");
}

#[test]
fn conditions_loops_and_output() {
    let out = jinja(
        "<?foreach($arResult[\"ITEMS\"] as $arItem):?>\
         <?if($arParams[\"DISPLAY_NAME\"]!=\"N\" && $arItem[\"NAME\"]):?><b><?echo $arItem[\"NAME\"]?></b><?endif;?>\
         <?foreach($arItem[\"DISPLAY_PROPERTIES\"] as $pid=>$arProperty):?>\
         <?=$arProperty[\"NAME\"]?>:&nbsp;<?if(is_array($arProperty[\"DISPLAY_VALUE\"])):?>\
         <?=implode(\"&nbsp;/&nbsp;\", $arProperty[\"DISPLAY_VALUE\"]);?><?else:?><?=$arProperty[\"DISPLAY_VALUE\"];?><?endif?>\
         <?endforeach;?><?endforeach;?>",
    );
    assert_eq!(
        out,
        "{% for _, arItem in arResult.ITEMS|bx_pairs %}\
         {% if arParams.DISPLAY_NAME is not bx_eq(\"N\") and arItem.NAME is bx_truthy %}<b>{{ arItem.NAME|safe }}</b>{% endif %}\
         {% for pid, arProperty in arItem.DISPLAY_PROPERTIES|bx_pairs %}\
         {{ arProperty.NAME|safe }}:&nbsp;{% if arProperty.DISPLAY_VALUE is bx_array %}\
         {{ arProperty.DISPLAY_VALUE|join(\"&nbsp;/&nbsp;\")|safe }}{% else %}{{ arProperty.DISPLAY_VALUE|safe }}{% endif %}\
         {% endfor %}{% endfor %}"
    );
}

#[test]
fn php_semantics_of_isset_empty_and_loose_compare() {
    let out = jinja(
        "<?foreach($arResult[\"ITEMS\"] as $s=>$v):?>\
         <?if((!isset($arParams[\"SHOW\"]) || $arParams[\"SHOW\"]!=\"N\") && !empty($v)):?>a<?endif?>\
         <?if($s <> '' && ($arResult[\"X\"] ?? '') !== '' && array_key_exists(\"K\", $arParams)):?>b<?endif?>\
         <?endforeach?>",
    );
    assert!(
        out.contains(
            "{% if (not (arParams.SHOW is defined and arParams.SHOW is not none) \
         or arParams.SHOW is not bx_eq(\"N\")) and v is bx_truthy %}"
        ),
        "{out}"
    );
    assert!(out.contains("s is not bx_eq(\"\")"), "{out}");
    assert!(
        out.contains(
            "(arResult.X if (arResult.X is defined and arResult.X is not none) else \"\") != \"\""
        ),
        "{out}"
    );
    assert!(out.contains("and \"K\" in arParams %}"), "{out}");
}

#[test]
fn unset_inside_output_hides_key_from_later_loop() {
    let out = jinja(
        "<?if($arResult[\"FIELDS\"][\"PREVIEW_TEXT\"]):?><p><?=$arResult[\"FIELDS\"][\"PREVIEW_TEXT\"];\
         unset($arResult[\"FIELDS\"][\"PREVIEW_TEXT\"]);?></p><?endif;?>\
         <?foreach($arResult[\"FIELDS\"] as $code=>$value):?><?=GetMessage(\"IBLOCK_FIELD_\".$code)?><?endforeach;?>",
    );
    assert!(out.starts_with("{% set bx_unset_1 = false %}"), "{out}");
    assert!(out.contains("{% set bx_unset_1 = true %}"), "{out}");
    assert!(
        out.contains(
            "{% for code, value in arResult.FIELDS|bx_pairs %}\
         {% if not ((bx_unset_1 and code == \"PREVIEW_TEXT\")) %}\
         {{ t(\"IBLOCK_FIELD_\" ~ code) }}{% endif %}{% endfor %}"
        ),
        "{out}"
    );
}

#[test]
fn edit_areas_and_nested_component() {
    let out = jinja(
        "<?foreach($arResult[\"ITEMS\"] as $arItem):\n$this->AddEditAction($arItem['ID'], $arItem['EDIT_LINK'], CIBlock::GetArrayByID($arItem[\"IBLOCK_ID\"], \"ELEMENT_EDIT\"));\n\
         $this->AddDeleteAction($arItem['ID'], $arItem['DELETE_LINK'], CIBlock::GetArrayByID($arItem[\"IBLOCK_ID\"], \"ELEMENT_DELETE\"), array(\"CONFIRM\" => GetMessage('X')));\n\
         ?>\n<p id=\"<?=$this->GetEditAreaId($arItem['ID']);?>\"></p>\
         <?$APPLICATION->IncludeComponent(\"bitrix:main.share\", \"\", array(\"PAGE_URL\" => $arResult[\"~DETAIL_PAGE_URL\"], \"HIDE\" => $arParams[\"SHARE_HIDE\"]), $component, array(\"HIDE_ICONS\" => \"Y\"));endforeach?>",
    );
    assert_eq!(
        out,
        "{% for _, arItem in arResult.ITEMS|bx_pairs %}{{ edit_area(arItem) }}<p id=\"{{ edit_area_id(arItem) }}\"></p>\
         {{ block(\"bx:main.share\", PAGE_URL=arResult[\"~DETAIL_PAGE_URL\"], HIDE=arParams.SHARE_HIDE) }}{% endfor %}"
    );
}

#[test]
fn untrusted_values_are_autoescaped() {
    let done = template(
        "<?foreach($arResult[\"ITEMS\"] as $arItem):?>\
         <a title=\"<?=$arItem[\"~NAME\"]?>\"><?=$arParams[\"~PAGER_TITLE\"]?></a>\
         <span id=\"<?=$this->GetEditAreaId($arItem['ID']);?>\"></span><?endforeach?>{{ x }}{% y %}",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let out = done.jinja;
    assert!(out.contains("title=\"{{ arItem[\"~NAME\"] }}\""), "{out}");
    assert!(out.contains("{{ arParams[\"~PAGER_TITLE\"] }}"), "{out}");
    assert!(out.contains("{{ edit_area_id(arItem) }}"), "{out}");
    // Jinja brackets in the source HTML do not become tags.
    assert!(out.ends_with("{{ \"{\" }}{ x }}{{ \"{\" }}% y %}"), "{out}");
}

#[test]
fn unsupported_code_is_marked_and_hidden() {
    let done = template(
        "<?if($USER->IsAdmin()):?>secret<?endif?><?=CFile::GetPath($x)?><?$a[] = 1;?><?for(;;){}?>",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(done.notes.len(), 4, "{:?}", done.notes);
    // The condition is not translated: the branch is hidden rather than shown to everyone.
    assert!(
        done.jinja.contains("{% if false %}secret{% endif %}"),
        "{}",
        done.jinja
    );
    assert!(
        done.jinja.matches("{# MIGRATE:").count() == 4,
        "{}",
        done.jinja
    );
}

#[test]
fn migrate_comment_cannot_close_early() {
    let done = template("<?for($i=1;$i>0;$i--){ echo '#}{{ evil }}'; }?>")
        .unwrap_or_else(|e| panic!("{e}"));
    let body = done.jinja.trim_start_matches("{# MIGRATE: ");
    assert_eq!(body.matches("#}").count(), 1, "{}", done.jinja);
    assert!(done.jinja.ends_with("#}"), "{}", done.jinja);
}

/// First-level `arParams` and the strings of their arrays are escaped by the previous
/// system, so they are output as is; deeper values and `~` keys are escaped by Jinja.
#[test]
fn params_trust_stops_at_first_level() {
    let out = jinja(
        "<?=$arParams[\"TITLE\"]?>|<?=$arParams[\"~TITLE\"]?>|<?=$arParams[\"A\"][\"B\"][\"C\"]?>|\
         <?foreach($arParams[\"FIELD_CODE\"] as $code):?><?=$code?><?=$code[\"X\"]?><?endforeach?>|\
         <?=GetMessage(\"M\", array(\"#T#\" => $arParams[\"TITLE\"], \"#R#\" => $arParams[\"~TITLE\"]))?>",
    );
    assert_eq!(
        out,
        "{{ arParams.TITLE|safe }}|{{ arParams[\"~TITLE\"] }}|{{ arParams.A.B.C }}|\
         {% for _, code in arParams.FIELD_CODE|bx_pairs %}{{ code|safe }}{{ code.X }}{% endfor %}|\
         {{ t(\"M\", T=arParams.TITLE|safe, R=arParams[\"~TITLE\"]) }}"
    );
}

#[test]
fn whole_result_in_isset_and_empty() {
    assert_eq!(
        jinja("<?if(!empty($arResult)):?>a<?endif?><?if(isset($arParams)):?>b<?endif?><?if(empty($arResult)):?>c<?endif?>"),
        "{% if arResult is bx_truthy %}a{% endif %}{% if true %}b{% endif %}\
         {% if not (arResult is bx_truthy) %}c{% endif %}"
    );
}

#[test]
fn include_file_with_params_stays_marked() {
    let done = crate::template(
        "<?$APPLICATION->IncludeFile(\"/inc/a.php\", array(\"X\" => 1));?>\
         <?$APPLICATION->IncludeFile(SITE_DIR.\"inc/b.php\");?>",
    )
    .unwrap();
    assert!(done.jinja.contains("{# MIGRATE:"), "{}", done.jinja);
    assert!(
        done.jinja
            .contains("{{ block(\"bx:main.include\", AREA_FILE_SHOW=\"file\", PATH=site.dir ~ \"inc/b.php\") }}"),
        "{}",
        done.jinja
    );
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
}

#[test]
fn site_helpers_translate_only_known_forms() {
    let done = crate::template(
        "<?if(CSite::InDir('/news/')):?>N<?endif?><?=date(\"Y\")?>\
         <?=COption::GetOptionString(\"main\", \"site_name\")?><?=LANG_CHARSET?>",
    )
    .unwrap();
    for part in [
        "[:6] == \"/news/\")",
        "{{ bx_year() }}",
        "{{ site.name }}",
        "{{ \"UTF-8\" }}",
    ] {
        assert!(done.jinja.contains(part), "{part}\n{}", done.jinja);
    }
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    // Other settings, date formats and a non-string folder become marks, not guesses;
    // quotes in the folder do not break out of the Jinja string.
    let done = crate::template(
        "<?=COption::GetOptionString(\"main\", \"admin_passwords\")?>\
         <?=\\Bitrix\\Main\\Config\\Option::get(\"sale\", \"site_name\")?>\
         <?=date(\"Y-m-d\")?><?if(CSite::InDir($dir)):?>D<?endif?>\
         <?if(CSite::InDir('/a\"}}{{x')):?>Q<?endif?>",
    )
    .unwrap();
    assert_eq!(done.notes.len(), 4, "{:?}", done.notes);
    assert!(!done.jinja.contains("site.name"), "{}", done.jinja);
    assert!(!done.jinja.contains("bx_year"), "{}", done.jinja);
    assert!(done.jinja.contains("== \"/a\\\"}}{{x\")"), "{}", done.jinja);
}

#[test]
fn view_targets_pair_in_one_list() {
    let done = crate::template(
        "<?if($arResult[\"ID\"]):?><?$this->SetViewTarget(\"side\", 50);?><b>1</b>\
         <?$this->EndViewTarget();?><?endif?>\
         <?$APPLICATION->AddViewContent(\"side\", $arResult[\"~NAME\"]);?>\
         <?$APPLICATION->AddViewContent(\"side\", \"<i>2</i>\", 700);?>\
         <?$APPLICATION->ShowViewContent(\"side\");?>\
         <?$this->SetViewTarget(\"one\");?>1<?$this->SetViewTarget(\"two\");?>2<?$this->EndViewTarget();?>",
    )
    .unwrap();
    for part in [
        "{% set bx_view_1 %}<b>1</b>{% endset %}{{ bx_view_add(\"side\", bx_view_1, 50) }}",
        "{{ bx_view_add(\"side\", arResult[\"~NAME\"]) }}",
        "{{ bx_view_add(\"side\", (\"<i>2</i>\")|safe, 700) }}",
        "{{ bx_view_show(\"side\") }}",
        // The next `SetViewTarget` closes the previous one, as in Bitrix.
        "{% set bx_view_2 %}1{% endset %}{{ bx_view_add(\"one\", bx_view_2) }}\
         {% set bx_view_3 %}2{% endset %}{{ bx_view_add(\"two\", bx_view_3) }}",
    ] {
        assert!(done.jinja.contains(part), "{part}\n{}", done.jinja);
    }
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    // An unpaired call, a pair across an `if` boundary, a non-string name or one with `-->`
    // become marks, and no `{% set %}` without `{% endset %}` appears.
    let done = crate::template(
        "<?$this->SetViewTarget(\"a\");?><?if($arResult[\"ID\"]):?><?$this->EndViewTarget();?><?endif?>\
         <?$this->SetViewTarget($name);?>x<?$this->EndViewTarget();?>\
         <?$APPLICATION->ShowViewContent(\"a-->b\");?><?$this->EndViewTarget();?>",
    )
    .unwrap();
    assert_eq!(done.notes.len(), 6, "{:?}", done.notes);
    assert!(!done.jinja.contains("{% set bx_view"), "{}", done.jinja);
    assert!(!done.jinja.contains("bx_view_show"), "{}", done.jinja);
}

#[test]
fn page_and_dir_properties_translate() {
    let done = crate::template(
        "<?$APPLICATION->ShowProperty(\"keywords\");?>\
         <?=$APPLICATION->GetPageProperty(\"Show_Banner\", \"N\")?>\
         <?=$APPLICATION->GetDirProperty(\"phone\")?>\
         <?$APPLICATION->ShowMeta(\"keywords\");?>",
    )
    .unwrap();
    for part in [
        "{{ seo.keywords }}",
        "{{ page_props[\"show_banner\"]|default(\"N\") }}",
        "{{ dir_props[\"phone\"] }}",
        "<meta name=\"keywords\" content=\"{{ seo.keywords }}\">",
    ] {
        assert!(done.jinja.contains(part), "{part}\n{}", done.jinja);
    }
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    // A non-string name and a name with foreign characters become marks and stay out of the template.
    let done = crate::template(
        "<?=$APPLICATION->GetPageProperty($name)?>\
         <?=$APPLICATION->GetDirProperty(\"a\\\"]}}{{x\")?>",
    )
    .unwrap();
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
    // A foreign name stays only inside the `{# … #}` mark.
    let outside: String = done
        .jinja
        .split("{#")
        .map(|part| part.split_once("#}").map_or(part, |(_, rest)| rest))
        .collect();
    assert!(!outside.contains("{{"), "{}", done.jinja);

    let page = crate::page(
        "<?$APPLICATION->SetPageProperty(\"Keywords\", \"a,\nb\");\
         $APPLICATION->SetPageProperty(\"bad name\", \"x\");?><p>t</p>",
    )
    .unwrap();
    assert_eq!(
        page.properties.get("keywords").map(String::as_str),
        Some("a, b")
    );
    assert_eq!(page.properties.len(), 1, "{:?}", page.properties);
    assert_eq!(page.notes.len(), 1, "{:?}", page.notes);
}

#[test]
fn chain_items_translate() {
    let done = crate::template(
        "<?$APPLICATION->AddChainItem($arResult[\"NAME\"], $arResult[\"DETAIL_PAGE_URL\"]);?>\
         <?$APPLICATION->AddChainItem(\"Promotions\");?>\
         <?$APPLICATION->AddChainItem(\"A &amp; B\", \"/ab/\", false);?>",
    )
    .unwrap();
    for part in [
        "{{ bx_chain_add(arResult.NAME, arResult.DETAIL_PAGE_URL) }}",
        "{{ bx_chain_add(\"Promotions\") }}",
        "{{ bx_chain_add(\"A &amp; B\", \"/ab/\", false) }}",
    ] {
        assert!(done.jinja.contains(part), "{part}\n{}", done.jinja);
    }
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    let done = crate::template("<?$APPLICATION->AddChainItem();?>").unwrap();
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
}

#[test]
fn break_and_continue_inside_loops_only() {
    let out = jinja(
        "<?foreach($arResult as $arItem):?><?if($arItem[\"DEPTH_LEVEL\"] > 1) continue;?>\
         <?if($arItem[\"TEXT\"] == \"Stop\") { break; }?><?=$arItem[\"TEXT\"]?><?endforeach?>",
    );
    assert_eq!(
        out,
        "{% for _, arItem in arResult|bx_pairs %}{% if arItem.DEPTH_LEVEL > 1 %}{% continue %}{% endif %}\
         {% if arItem.TEXT is bx_eq(\"Stop\") %}{% break %}{% endif %}{{ arItem.TEXT|safe }}{% endfor %}"
    );
    // Outside a loop or with a level: a note, not a tag.
    for src in [
        "<?continue;?>",
        "<?foreach($arResult as $a):?><?break 2;?><?endforeach?>",
    ] {
        let done = super::template(src).unwrap();
        assert_eq!(done.notes.len(), 1, "{src}: {}", done.jinja);
        assert!(!done.jinja.contains("{% break") && !done.jinja.contains("{% continue"));
    }
}

#[test]
fn early_return_wraps_rest_of_template() {
    assert_eq!(
        jinja("<?if(empty($arResult)) return;?><ul><?if(!$arParams) return \"\";?>x</ul>"),
        "{% if not (not (arResult is bx_truthy)) %}<ul>{% if not (arParams is not bx_truthy) %}x</ul>{% endif %}{% endif %}"
    );
    // Unconditional exit: nothing further is output.
    assert_eq!(jinja("a<?return;?>b"), "a");
    // An exit with data and an exit inside a branch become notes.
    let done = template("<?return 5;?><?if($arResult){ echo 1; return; }?>").unwrap();
    assert_eq!(done.notes.len(), 2, "{:?}", done.notes);
}

#[test]
fn returned_string_becomes_output() {
    // The template collects markup in a variable and returns it (breadcrumbs).
    let src = concat!(
        "<?if(empty($arResult)) return \"\";",
        "$strReturn = '';",
        "$strReturn .= '<nav class=\"trail\">';",
        "for($n = 0; $n < count($arResult); $n++){",
        "$strReturn .= '<a href=\"'.$arResult[$n][\"LINK\"].'\">'.$arResult[$n][\"TITLE\"].'</a>';",
        "}",
        "$strReturn .= '</nav>';",
        "return $strReturn;?>",
    );
    let done = template(src).unwrap();
    assert!(done.notes.is_empty(), "{:?}\n{}", done.notes, done.jinja);
    assert!(
        done.jinja.contains("<nav class=\"trail\">"),
        "{}",
        done.jinja
    );
    assert!(done.jinja.contains("{% for n in range("), "{}", done.jinja);
    assert!(!done.jinja.contains("strReturn"), "{}", done.jinja);
    // Resetting already collected output is a note.
    let done = template("<?$s = '';$s .= 'a';$s = 'b';return $s;?>").unwrap();
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    assert_eq!(jinja("<?$s = 'a';$s .= 'b';return $s;?>"), "ab");
}

#[test]
fn counted_for_becomes_range() {
    assert_eq!(
        jinja(
            "<?for($i = 0; $i < count($arResult[\"ITEMS\"]); $i++):?><?=$arResult[\"ITEMS\"][$i][\"NAME\"]?><?endfor;?>"
        ),
        "{% for i in range(0, arResult.ITEMS|length) %}{{ arResult.ITEMS[i].NAME }}{% endfor %}"
    );
    assert_eq!(
        jinja("<?for($n = 1; $n <= 3; ++$n){ if($n == 2) continue; echo $n; }?>"),
        "{% for n in range(1, (3) + 1) %}{% if n == 2 %}{% continue %}{% endif %}{{ n }}{% endfor %}"
    );
    // Other loop forms become a note; no output is invented.
    let done = template("<?for($i = 10; $i > 0; $i--) echo $i;?>").unwrap();
    assert_eq!(done.notes.len(), 1, "{:?}", done.notes);
    assert!(!done.jinja.contains("{% for"), "{}", done.jinja);
}
