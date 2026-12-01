// A 1C-Bitrix style API over bystrex.*: the same names, signatures
// and behavior, so code ported from init.php stays recognizable.
(() => {
  const bx = globalThis.bystrex;
  const call = globalThis.__bx_call;
  const events = JSON.parse(globalThis.__bx_bitrix);
  for (const key of ["__bx_call", "__bx_bitrix"]) delete globalThis[key];

  // $APPLICATION->ThrowException / GetException.
  let exception = null;
  const APPLICATION = Object.freeze({
    ThrowException(msg, id = false) {
      exception = Object.freeze({ msg: String(msg), id, GetString: () => String(msg), GetID: () => id });
    },
    GetException: () => exception ?? false,
    ResetException() {
      exception = null;
    },
  });

  // An OnBefore… handler: `return false` or an exception cancels the action.
  const before = async (ctx, fn, arg) => {
    exception = null;
    const result = await fn(arg);
    if (result === false) ctx.cancel(exception ? exception.msg : "");
  };
  const saved = (ctx) => ({
    ...ctx.fields,
    ID: ctx.result === false ? ctx.id ?? false : ctx.result,
    RESULT: ctx.result,
    RESULT_MESSAGE: ctx.message ?? "",
  });
  // A Bitrix event → a wrapper over a Bystrex event handler.
  const adapters = {
    OnBeforeIBlockElementAdd: (fn) => (ctx) => (ctx.id == null ? before(ctx, fn, ctx.fields) : undefined),
    OnBeforeIBlockElementUpdate: (fn) => (ctx) => (ctx.id != null ? before(ctx, fn, ctx.fields) : undefined),
    OnAfterIBlockElementAdd: (fn) => (ctx) => (ctx.id == null ? fn(saved(ctx)) : undefined),
    OnAfterIBlockElementUpdate: (fn) => (ctx) => (ctx.id != null ? fn(saved(ctx)) : undefined),
    OnBeforeIBlockElementDelete: (fn) => (ctx) => before(ctx, fn, ctx.id),
    OnAfterIBlockElementDelete: (fn) => (ctx) => fn(ctx.fields),
  };
  // `sort` is accepted for compatibility; handlers run in subscription order.
  const AddEventHandler = (module, event, fn, _sort = 100) => {
    if (typeof fn !== "function") throw new TypeError("AddEventHandler: the handler must be a function");
    const name = events[event];
    if (!name) throw new Error(`event "${event}" of module ${module} is not supported`);
    bx.on(name, (adapters[event] ?? ((f) => (ctx) => f(ctx)))(fn));
  };

  // A query result: CIBlockResult / CDBResult.
  class CIBlockResult {
    constructor(rows, nav) {
      this.arResult = rows;
      this.position = 0;
      this.NavPageCount = nav ? nav.page_count : 1;
      this.NavPageNomer = nav ? nav.page ?? 0 : 1;
      this.NavRecordCount = nav ? nav.record_count : rows.length;
    }
    Fetch() {
      return this.position < this.arResult.length ? this.arResult[this.position++] : false;
    }
    GetNext() {
      const row = this.Fetch();
      if (!row) return false;
      // As in Bitrix: values are escaped, the originals have the "~" prefix.
      const out = {};
      for (const [k, v] of Object.entries(row)) {
        out[k] = typeof v === "string" ? escape(v) : v;
        out[`~${k}`] = v;
      }
      return out;
    }
    SelectedRowsCount() {
      return this.arResult.length;
    }
  }
  const escape = (s) =>
    s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

  // An empty PHP array arrives as `[]`: where a "key → value" set is needed, it is an empty object.
  const fields = (v) => (Array.isArray(v) && v.length === 0 ? {} : v);

  class CIBlockElement {
    constructor() {
      this.LAST_ERROR = "";
    }
    static GetList(arOrder = { SORT: "ASC" }, arFilter = {}, arGroupBy = false, arNavStartParams = false, arSelectFields = []) {
      const params = { order: fields(arOrder), filter: fields(arFilter), select: arSelectFields ?? [] };
      if (arGroupBy !== false && arGroupBy != null) params.group = arGroupBy;
      if (arNavStartParams) params.nav = arNavStartParams;
      if (Array.isArray(arGroupBy) && arGroupBy.length === 0) return bx.iblock.count(params);
      if (arNavStartParams && arNavStartParams.nPageSize) {
        const page = bx.iblock.page(params);
        return new CIBlockResult(page.rows, page.nav);
      }
      return new CIBlockResult(bx.iblock.list(params), null);
    }
    static GetByID(id) {
      return CIBlockElement.GetList({}, { ID: Number(id) });
    }
    static Delete(id) {
      try {
        return bx.iblock.delete(id);
      } catch (e) {
        APPLICATION.ThrowException(e instanceof Error ? e.message : String(e));
        return false;
      }
    }
    Add(arFields) {
      return this.#attempt(() => bx.iblock.add(fields(arFields)));
    }
    Update(id, arFields) {
      return this.#attempt(() => bx.iblock.update(id, fields(arFields)));
    }
    // A write error goes to LAST_ERROR with false, as in Bitrix.
    #attempt(write) {
      this.LAST_ERROR = "";
      try {
        return write();
      } catch (e) {
        this.LAST_ERROR = e instanceof Error ? e.message : String(e);
        return false;
      }
    }
  }

  const option = (module, name, def) => {
    const value = call("settings.get", { module, code: name });
    return value === null || value === undefined || value === "" ? def : value;
  };
  const COption = Object.freeze({
    GetOptionString: (module, name, def = "") => String(option(module, name, def)),
    GetOptionInt: (module, name, def = 0) => parseInt(option(module, name, def), 10) || 0,
  });
  const includeModule = (id) => call("module.included", { id: String(id) });

  // CEvent::Send: the message is sent from the queue; Bystrex has one site (LID). The event
  // code is case-insensitive in Bitrix and upper case in Bystrex.
  const sendMail = (event, mailFields) =>
    call("mail.send", { event: String(event).toUpperCase(), fields: mailFields ?? {} });
  const CEvent = Object.freeze({
    Send: (event, _lid, arFields) => sendMail(event, arFields),
    SendImmediate: (event, _lid, arFields) => (sendMail(event, arFields), "Y"),
  });
  const MailEvent = Object.freeze({
    send(data) {
      const id = sendMail(data.EVENT_NAME, data.C_FIELDS);
      return Object.freeze({ isSuccess: () => true, getId: () => id, getErrorMessages: () => [] });
    },
  });

  // Currencies: the core computes in fixed point; a decimal string arrives here.
  const amount = (v) => String(v ?? "").trim();
  const getBaseCurrency = () => call("currency.base", {}) ?? "";
  const convertCurrency = (sum, from, to, date = "") =>
    Number(call("currency.convert", { amount: amount(sum), from: String(from), to: String(to), date: String(date ?? "") }));
  const convertFactor = (from, to, date = "") =>
    Number(call("currency.factor", { from: String(from), to: String(to), date: String(date ?? "") }));
  const CCurrency = Object.freeze({ GetBaseCurrency: getBaseCurrency });
  const CCurrencyRates = Object.freeze({
    ConvertCurrency: convertCurrency,
    GetConvertFactor: convertFactor,
    GetConvertFactorEx: convertFactor,
  });
  const CCurrencyLang = Object.freeze({
    CurrencyFormat: (price, currency, useTemplate = true) =>
      call("currency.format", { amount: amount(price), code: String(currency), template: useTemplate !== false }),
  });

  const EventManager = Object.freeze({
    getInstance: () =>
      Object.freeze({
        addEventHandler: (module, event, fn, _include, sort) => AddEventHandler(module, event, fn, sort),
      }),
  });

  const define = (name, value) =>
    Object.defineProperty(globalThis, name, { value, enumerable: false, writable: false });
  define("APPLICATION", APPLICATION);
  define("AddEventHandler", AddEventHandler);
  define("CIBlockElement", CIBlockElement);
  define("CIBlockResult", CIBlockResult);
  define("COption", COption);
  define("CEvent", CEvent);
  define("CModule", Object.freeze({ IncludeModule: includeModule }));
  define("CCurrency", CCurrency);
  define("CCurrencyRates", CCurrencyRates);
  define("CCurrencyLang", CCurrencyLang);
  define(
    "Bitrix",
    Object.freeze({
      Main: Object.freeze({
        Loader: Object.freeze({ includeModule }),
        Mail: Object.freeze({ Event: MailEvent }),
        EventManager,
        Config: Object.freeze({ Option: Object.freeze({ get: (module, name, def = "") => option(module, name, def) }) }),
      }),
      Currency: Object.freeze({
        CurrencyManager: Object.freeze({ getBaseCurrency }),
      }),
    }),
  );
})();
