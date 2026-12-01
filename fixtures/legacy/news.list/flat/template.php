<?if(!defined("B_PROLOG_INCLUDED") || B_PROLOG_INCLUDED!==true) die();?>
<?php
/** @var array $arParams */
/** @var array $arResult */
$this->setFrameMode(true);
if (empty($arResult["ITEMS"])) return;
?>
<div class="demo-news">
<?if($arParams["DISPLAY_TOP_PAGER"]):?>
	<div class="demo-top"><?=$arResult["NAV_STRING"]?></div>
<?endif;?>
<?foreach($arResult["ITEMS"] as $arItem):?>
	<?
	$this->AddEditAction($arItem['ID'], $arItem['EDIT_LINK'], CIBlock::GetArrayByID($arItem["IBLOCK_ID"], "ELEMENT_EDIT"));
	$this->AddDeleteAction($arItem['ID'], $arItem['DELETE_LINK'], CIBlock::GetArrayByID($arItem["IBLOCK_ID"], "ELEMENT_DELETE"), array("CONFIRM" => GetMessage('DEMO_DELETE_CONFIRM')));
	?>
	<div class="demo-item" id="<?=$this->GetEditAreaId($arItem['ID']);?>">
		<?if($arParams["DISPLAY_DATE"] != "N" && $arItem["DISPLAY_ACTIVE_FROM"]):?>
			<span class="demo-date"><?echo $arItem["DISPLAY_ACTIVE_FROM"]?></span>
			<time class="demo-long-date"><?=CIBlockFormatProperties::DateFormat("j F Y", MakeTimeStamp($arItem["ACTIVE_FROM"], CSite::GetDateFormat()))?></time>
		<?endif?>
		<?if(!$arParams["HIDE_LINK_WHEN_NO_DETAIL"] || ($arItem["DETAIL_TEXT"] && $arResult["USER_HAVE_ACCESS"])):?>
			<a href="<?=$arItem["DETAIL_PAGE_URL"]?>"><b><?=$arItem["NAME"]?></b></a>
		<?else:?>
			<b class="demo-nolink"><?=$arItem["NAME"]?></b>
		<?endif;?>
		<?if(!empty($arItem["PREVIEW_TEXT"])):?>
			<p><?=$arItem["PREVIEW_TEXT"];?></p>
		<?endif;?>
		<?foreach($arItem["DISPLAY_PROPERTIES"] as $pid => $arProperty):?>
			<small class="demo-prop"><?=$arProperty["NAME"]?>:&nbsp;<?if(is_array($arProperty["DISPLAY_VALUE"])):?><?=implode("&nbsp;/&nbsp;", $arProperty["DISPLAY_VALUE"]);?><?else:?><?=$arProperty["DISPLAY_VALUE"];?><?endif?></small>
		<?endforeach;?>
	</div>
<?endforeach;?>
<?if($arParams["DISPLAY_BOTTOM_PAGER"]):?>
	<div class="demo-bottom"><?=$arResult["NAV_STRING"]?></div>
<?endif;?>
<?if($arParams["SHOW_EXTRA"] == "Y"):?><p class="demo-extra">+</p><?endif?>
<p class="demo-title"><?=($arParams["PAGER_TITLE"] ?? "")?></p>
<a class="demo-share" href="/share/?title=<?=urlencode($arParams["~PAGER_TITLE"])?>&amp;raw=<?=rawurlencode($arParams["~PAGER_TITLE"])?>">+</a>
<script>window.pageTitle = '<?=CUtil::JSEscape($arParams["~PAGER_TITLE"])?>';</script>
<ol class="demo-index"><?for($i = 0; $i < count($arResult["ITEMS"]); $i++):?><li><?=$arResult["ITEMS"][$i]["NAME"]?></li><?endfor;?></ol>
<p class="demo-more"><?=GetMessage("DEMO_MORE", array("#TITLE#" => $arParams["PAGER_TITLE"]))?></p>
</div>
