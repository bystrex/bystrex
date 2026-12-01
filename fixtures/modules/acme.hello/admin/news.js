// The /bitrix/admin/acme_hello_news.php page: the list of site news.
const newsList = (request, errors) => {
  const size = COption.GetOptionInt("acme.hello", "limit", 20);
  const page = Number(request.query.PAGEN_1 ?? 1);
  const res = CIBlockElement.GetList(
    { ID: "ASC" },
    { IBLOCK_CODE: "news" },
    false,
    { nPageSize: size, iNumPage: page },
    ["ID", "NAME", "ACTIVE"],
  );
  const rows = [];
  let row;
  while ((row = res.GetNext())) {
    rows.push({ id: row.ID, cells: [row.NAME, row.ACTIVE === "Y", Number(row.ID)] });
  }
  return {
    list: {
      title: `${bystrex.settings.get("greeting")}: news`,
      columns: ["Name", "Active", "ID"],
      rows,
      actions: [{ value: "deactivate", title: "deactivate" }],
      total: res.NavRecordCount,
      page_size: size,
      errors,
    },
  };
};

bystrex.admin.page("news", (request) => {
  if (request.method !== "POST") return newsList(request, []);
  // Group action: deactivate the selected ones. Errors come from LAST_ERROR, as in Bitrix.
  const el = new CIBlockElement();
  const errors = [];
  for (const id of [].concat(request.form.ID ?? [])) {
    if (!el.Update(Number(id), { ACTIVE: "N" })) errors.push(`Element ${id}: ${el.LAST_ERROR}`);
  }
  return errors.length ? newsList(request, errors) : { redirect: request.url };
});
