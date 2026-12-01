<?if(!defined("B_PROLOG_INCLUDED") || B_PROLOG_INCLUDED!==true) die();?>
</main>
<footer>
	<?$APPLICATION->IncludeComponent("bitrix:sale.basket.basket.line", "", Array("PATH_TO_BASKET" => SITE_DIR."personal/cart/"));?>
	<?$APPLICATION->IncludeComponent("bitrix:main.include", "", Array("AREA_FILE_SHOW" => "file", "PATH" => SITE_DIR."include/copyright.php"));?>
	<p class="note"><?=GetMessage("FOOTER_NOTE")?></p>
	<p class="copy">&copy; <?=date("Y")?> <?=COption::GetOptionString("main", "site_name")?></p>
	<address><?$APPLICATION->IncludeFile("include_areas/address.php", Array(), Array("MODE" => "text", "NAME" => "address"));?></address>
	<?$APPLICATION->IncludeFile(SITE_DIR."include/schedule.php", array(), array("MODE" => "html"))?>
	<?$APPLICATION->IncludeFile("include_areas/socials.php");?>
</footer>
</body>
</html>
