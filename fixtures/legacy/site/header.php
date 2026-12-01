<?if(!defined("B_PROLOG_INCLUDED") || B_PROLOG_INCLUDED!==true) die();
IncludeTemplateLangFile(__FILE__);
?><!DOCTYPE html>
<html lang="<?=LANGUAGE_ID?>">
<head>
	<meta charset="<?=LANG_CHARSET?>">
	<title><?$APPLICATION->ShowTitle()?></title>
	<?$APPLICATION->ShowHead();?>
	<?$APPLICATION->SetAdditionalCSS(SITE_TEMPLATE_PATH."/css/print.css");?>
</head>
<body>
<?$APPLICATION->ShowPanel()?>
<aside class="side"><?$APPLICATION->ShowViewContent("sidebar");?></aside>
<header class="top">
	<a class="logo" href="<?=SITE_DIR?>"><img src="<?=SITE_TEMPLATE_PATH?>/images/logo.svg" alt="<?=GetMessage("LOGO_ALT")?>"></a>
	<?$APPLICATION->IncludeComponent("bitrix:menu", "top", Array(
		"ROOT_MENU_TYPE" => "top",
		"MAX_LEVEL" => "1",
		"MENU_CACHE_TYPE" => "A",
		"MENU_CACHE_TIME" => "3600",
		"MENU_CACHE_GET_VARS" => array(),
		"USE_EXT" => "N",
		"ALLOW_MULTI_SELECT" => "N"
		),
		false
	);?>
	<?$APPLICATION->IncludeComponent("bitrix:search.form", "flat", Array("PAGE" => SITE_DIR."search/"));?>
	<?$APPLICATION->IncludeComponent("bitrix:main.include", "", Array(
		"AREA_FILE_SHOW" => "file",
		"PATH" => SITE_TEMPLATE_PATH."/include_areas/phone.php",
		"EDIT_TEMPLATE" => ""
		),
		false
	);?>
</header>
<?$APPLICATION->IncludeComponent("bitrix:breadcrumb", "", Array("START_FROM" => "0", "PATH" => "", "SITE_ID" => SITE_ID));?>
<?if ($APPLICATION->GetCurPage(true) == SITE_DIR."index.php"):?><p class="home-promo">Home</p><?endif?>
<?if ($APPLICATION->GetCurPage(false) != SITE_DIR):?><p class="inner-page">Section</p><?endif;?>
<?if(CSite::InDir('/promo/')):?><p class="promo-banner">Deals of the week</p><?endif?>
<main>
	<h1 class="page-title"><?$APPLICATION->ShowTitle(false)?></h1>
