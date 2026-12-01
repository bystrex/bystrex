// Plugin environment: the `bystrex` object and the event dispatcher.
// The core defines the `__bx_*` host functions; a plugin does not need them directly.
(() => {
  const handlers = Object.create(null);
  const pages = Object.create(null);
  // The site's own component (`local/components/<ns>/<name>/component.js`): a function arParams → arResult.
  let component = null;
  const host = globalThis.__bx_host;
  const log = globalThis.__bx_log;
  const allowed = JSON.parse(globalThis.__bx_events);
  // The third-party module the code runs in; null for site code.
  const own = globalThis.__bx_module ?? null;
  for (const key of ["__bx_host", "__bx_log", "__bx_events", "__bx_module"]) delete globalThis[key];

  const text = (v) => {
    if (typeof v === "string") return v;
    try {
      return JSON.stringify(v);
    } catch (_) {
      return String(v);
    }
  };
  const call = (method, args) => JSON.parse(host(method, JSON.stringify(args ?? null)));
  const describe = (e) => {
    if (e instanceof Error) return e.stack ? `${e}\n${e.stack}` : String(e);
    return String(e);
  };

  globalThis.bystrex = Object.freeze({
    on(name, fn) {
      if (typeof fn !== "function") throw new TypeError("bystrex.on: the handler must be a function");
      if (!Object.prototype.hasOwnProperty.call(allowed, name)) {
        throw new Error(`event "${name}" does not exist`);
      }
      if (allowed[name]) throw new Error(allowed[name]);
      (handlers[name] ||= []).push(fn);
    },
    log: (...args) => log("info", args.map(text).join(" ")),
    warn: (...args) => log("warn", args.map(text).join(" ")),
    error: (...args) => log("error", args.map(text).join(" ")),
    admin: Object.freeze({
      // A package admin page: the handler gets the request and returns a list or a form.
      page(name, fn) {
        if (typeof fn !== "function") throw new TypeError("bystrex.admin.page: the handler must be a function");
        if (!/^[a-z0-9_]+$/.test(String(name))) throw new Error("bystrex.admin.page: the name must be lowercase ASCII letters, digits or _");
        pages[name] = fn;
      },
    }),
    component(fn) {
      if (typeof fn !== "function") throw new TypeError("bystrex.component: a function (arParams) => arResult is required");
      if (component) throw new Error("bystrex.component: the component is already declared in the file");
      component = fn;
    },
    // `result_modifier.js` in a component template folder: edits arResult before the template.
    // The function changes the object in place or returns a new one.
    resultModifier(fn) {
      if (typeof fn !== "function") {
        throw new TypeError("bystrex.resultModifier: a function (arResult, arParams) => arResult is required");
      }
      if (component) throw new Error("bystrex.resultModifier: the handler is already declared in the file");
      component = async ({ arResult, arParams }) => {
        const result = await fn(arResult, arParams);
        return result === undefined ? arResult : result;
      };
    },
    // Module settings: your own without the second argument, others with the module id.
    settings: Object.freeze({
      get: (code, module) => call("settings.get", { module: module ?? own, code }),
      all: (module) => call("settings.all", { module: module ?? own }),
    }),
    module: own,
    iblock: Object.freeze({
      list: (params) => call("iblock.list", params ?? {}),
      count: (params) => call("iblock.count", params ?? {}),
      page: (params) => call("iblock.page", params ?? {}),
      get: (id) => call("iblock.get", { id }),
      add: (fields) => call("iblock.add", fields),
      update: (id, fields) => call("iblock.update", { id, fields }),
      delete: (id) => call("iblock.delete", { id }),
    }),
    mail: Object.freeze({
      send: (event, fields) => call("mail.send", { event: String(event), fields: fields ?? {} }),
    }),
  });
  // For the compatibility layer (compat.js); it takes the function and deletes it.
  Object.defineProperty(globalThis, "__bx_call", { value: call, configurable: true });
  globalThis.console = Object.freeze({
    log: globalThis.bystrex.log,
    info: globalThis.bystrex.log,
    warn: globalThis.bystrex.warn,
    error: globalThis.bystrex.error,
  });

  Object.defineProperty(globalThis, "__bx_pages_of", {
    value: () => JSON.stringify(Object.keys(pages)),
  });
  // A call from the core: the result is in `__bx_done`, the plugin thread takes it.
  const settle = (run) => {
    globalThis.__bx_done = undefined;
    Promise.resolve()
      .then(run)
      .then(
        (data) => {
          globalThis.__bx_done = JSON.stringify({ ok: true, data: data ?? null });
        },
        (e) => {
          globalThis.__bx_done = JSON.stringify({ ok: false, error: describe(e) });
        },
      );
  };
  Object.defineProperty(globalThis, "__bx_page", {
    value: (name, json) =>
      settle(() => {
        const fn = pages[name];
        if (!fn) throw new Error(`no page "${name}"`);
        return fn(JSON.parse(json));
      }),
  });
  Object.defineProperty(globalThis, "__bx_component_of", {
    value: () => component !== null,
  });
  Object.defineProperty(globalThis, "__bx_component", {
    value: (_name, json) =>
      settle(async () => {
        if (!component) throw new Error("the component is not declared: call bystrex.component(fn)");
        const result = await component(JSON.parse(json));
        if (result === null || typeof result !== "object" || Array.isArray(result)) {
          throw new TypeError("the component must return an arResult object");
        }
        return result;
      }),
  });
  Object.defineProperty(globalThis, "__bx_events_of", {
    value: () => JSON.stringify(Object.keys(handlers)),
  });
  Object.defineProperty(globalThis, "__bx_dispatch", {
    value: (name, json) => {
      globalThis.__bx_done = undefined;
      const ctx = JSON.parse(json);
      const state = { cancelled: null, redirect: null };
      Object.defineProperty(ctx, "cancel", {
        value: (reason) => {
          state.cancelled = reason == null ? "Operation cancelled" : String(reason);
        },
      });
      Object.defineProperty(ctx, "redirect", {
        value: (url) => {
          state.redirect = String(url);
        },
      });
      let chain = Promise.resolve();
      for (const fn of handlers[name] || []) {
        chain = chain.then(() => (state.cancelled || state.redirect ? undefined : fn(ctx)));
      }
      chain.then(
        () => {
          globalThis.__bx_done = JSON.stringify({
            ok: true,
            data: ctx,
            cancelled: state.cancelled,
            redirect: state.redirect,
          });
        },
        (e) => {
          globalThis.__bx_done = JSON.stringify({ ok: false, error: describe(e) });
        },
      );
    },
  });
})();
