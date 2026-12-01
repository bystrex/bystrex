// Module entry point, like include.php: event subscriptions in the Bitrix style.
AddEventHandler("iblock", "OnBeforeIBlockElementAdd", (arFields) => {
  if (stopWordIn(arFields.NAME)) {
    APPLICATION.ThrowException("The name contains a forbidden word.");
    return false;
  }
  return true;
});
