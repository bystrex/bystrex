<?if(!defined("B_PROLOG_INCLUDED") || B_PROLOG_INCLUDED!==true) die();?>
<?foreach($arResult["ITEMS"] as $arItem):?>
	<article class="card"><a href="<?=$arItem["DETAIL_PAGE_URL"]?>"><?=$arItem["NAME"]?></a> <small><?=GetMessage("CARD_MORE")?></small></article>
<?endforeach?>
