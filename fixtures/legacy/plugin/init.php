<?php
// A sample site init.php for `bystrex migrate plugin`.
use Bitrix\Main\Loader;
use Bitrix\Main\EventManager;

require_once __DIR__ . '/include/helpers.php';

AddEventHandler("iblock", "OnBeforeIBlockElementUpdate", ["CatalogGuard", "checkPrice"]);
AddEventHandler("iblock", "OnAfterIBlockElementAdd", "notifyManager");
AddEventHandler("main", "OnPageStart", function () {
    define("SITE_MODE", "shop");
});
EventManager::getInstance()->addEventHandler("sale", "OnSaleOrderPaid", [OrderHooks::class, "paid"]);

class CatalogGuard
{
    public static function checkPrice(&$arFields)
    {
        if (!Loader::includeModule("catalog")) {
            return true;
        }
        if ((int)$arFields["PROPERTY_VALUES"]["PRICE"] < 0) {
            global $APPLICATION;
            $APPLICATION->ThrowException("The price cannot be negative");
            return false;
        }
        return true;
    }
}

class OrderHooks
{
    public static function paid($event)
    {
        global $DB;
        $DB->Query("UPDATE my_stats SET paid = paid + 1");
        $log = <<<TXT
order "{$event}" paid
TXT;
        file_put_contents($_SERVER["DOCUMENT_ROOT"] . "/upload/paid.log", $log, FILE_APPEND);
    }
}

function notifyManager($arFields)
{
    $res = CIBlockElement::GetList([], ["ID" => $arFields["ID"]], false, false, ["ID", "NAME"]);
    if ($row = $res->Fetch()) {
        CEvent::Send("NEW_ELEMENT", SITE_ID, ["NAME" => $row["NAME"]]);
        CIBlockSection::GetNavChain($row["IBLOCK_ID"], $row["IBLOCK_SECTION_ID"]);
    }
    $ch = curl_init("https://crm.example.test/hook");
    curl_exec($ch);
}
