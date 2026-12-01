//! `local/php_interface/bystrex.d.ts`: types of the plugin API, events and the site's infoblock properties.

use std::fmt::Write;

use crate::events::{is_sync, EventDef, Module, EVENTS};
use crate::schema::{IblockSchema, PropertySchema, PropertyType};
use crate::Project;

const HEAD: &str = r#"// Bystrex writes this file when the schema or settings change (bystrex dev, init, import).
// Do not edit it: changes will be lost. Hints work in a plugin with `// @ts-check`.

/** A date field value: `YYYY-MM-DD HH:MM:SS` in site time. */
type BxDate = string;

/** Element fields with 1C-Bitrix names. */
interface BxElement<P = Record<string, unknown>> {
  ID: number;
  IBLOCK_ID: number;
  IBLOCK_SECTION_ID: number | null;
  NAME: string;
  CODE: string | null;
  XML_ID: string | null;
  ACTIVE: "Y" | "N";
  SORT: number;
  ACTIVE_FROM: BxDate | null;
  ACTIVE_TO: BxDate | null;
  PREVIEW_TEXT: string | null;
  DETAIL_TEXT: string | null;
  DETAIL_PAGE_URL: string | null;
  PROPERTIES: P;
}

/** Fields for `bystrex.iblock.add` and `update`, as in Bitrix: properties in `PROPERTY_VALUES`
 * (a list value is the text or the option ID), dates in the site format `DD.MM.YYYY HH:MM:SS`. */
type BxElementFields<P = Record<string, unknown>> = Partial<
  Omit<BxElement<P>, "ID" | "PROPERTIES" | "DETAIL_PAGE_URL" | "ACTIVE_FROM" | "ACTIVE_TO">
> & {
  ACTIVE_FROM?: string | null;
  ACTIVE_TO?: string | null;
  /** All sections of the element; the main one is `IBLOCK_SECTION_ID` or the first. */
  IBLOCK_SECTION?: number[];
  PROPERTY_VALUES?: { [K in keyof P]?: P[K] | number | number[] | null };
};

/** Query parameters, as in `CIBlockElement::GetList`. */
interface BxListParams<C extends keyof BxIblocks = keyof BxIblocks> {
  /** Infoblock code; `filter.IBLOCK_ID` can be used instead. */
  iblock?: C;
  /** Sorting in key order: `{ SORT: "asc", ID: "desc" }`; `"asc,nulls"`, `"nulls,desc"`,
   * `PROPERTY_<CODE>`, `PROPERTYSORT_<CODE>`, `{ ID: [9, 3, 5] }`. If omitted, `SORT` ascending. */
  order?: Record<string, string | number[]>;
  /** A filter with Bitrix prefixes: `">=DATE_ACTIVE_FROM"`, `"!CODE"`, `"%NAME"`, `"?NAME"`,
   * `"PROPERTY_BRAND"`, `"PROPERTY_BRAND.NAME"`, subconditions `{ 0: { LOGIC: "OR", ... } }`. */
  filter?: Record<string, unknown>;
  /** Row fields: `["ID", "NAME", "PROPERTY_BRAND"]`; empty means all element fields. */
  select?: string[];
  /** Grouping: rows `{ fields..., CNT }`. */
  group?: string[];
  /** A row for a template: values are escaped, the originals are in `~KEY`. */
  template?: boolean;
  /** A page `{ nPageSize: 20, iNumPage: 1 }` or a slice `{ nTopCount: 5, nOffset: 10 }`. */
  nav?: { nPageSize?: number; iNumPage?: number; checkOutOfRange?: boolean; nTopCount?: number; nOffset?: number };
}

/** A result row, as in `GetList`: values are strings, empty ones are `null`. */
type BxRow = Record<string, string | null>;

/** Page navigation of a query. */
interface BxNav {
  page_count: number;
  /** `null` means the page is out of range with `checkOutOfRange`. */
  page: number | null;
  record_count: number;
  page_size: number;
}

/** Event control: available in synchronous events (`before:*`, `calc:*`). */
interface BxControl {
  /** Cancel the action; the user sees the text. */
  cancel(reason: string): void;
  /** Redirect the request (only `before:page.render`). */
  redirect(url: string): void;
}

/** Element save: `id` is `null` when adding (before the save).
 * In `before:element.save` the fields can be changed, or the write cancelled with `ctx.cancel(text)`. */
interface BxElementSave<C extends keyof BxIblocks = keyof BxIblocks> {
  iblock: C;
  id: number | null;
  /** Only the passed fields plus `IBLOCK_ID` and `ID`. */
  fields: BxElementFields<BxIblocks[C]> & { IBLOCK_ID?: number; ID?: number };
}

/** After a save, both successful and rejected. */
interface BxElementSaved<C extends keyof BxIblocks = keyof BxIblocks> extends BxElementSave<C> {
  /** The element ID, or `false` if the write was rejected. */
  result: number | false;
  /** The error text, as in Bitrix: messages ending with `<br>`. */
  message?: string;
}

/** A result of the `forms/<code>.toml` web form is saved and the message is queued. */
interface BxFormResult {
  form: string;
  result_id: number;
  /** Values by field code; checkbox lists are arrays. */
  fields: Record<string, string | string[]>;
}

/** Deletion: `iblock` is `null` if there is no such element. */
interface BxElementDelete {
  iblock: keyof BxIblocks | null;
  id: number;
}

/** After deletion: the fields of the deleted element. */
interface BxElementDeleted extends BxElementDelete {
  fields: { ID: number; IBLOCK_ID: number; CODE: string; NAME: string; XML_ID: string | null };
}

/** A request to a module admin page. */
interface BxAdminRequest {
  method: "GET" | "POST";
  query: Record<string, string>;
  form: Record<string, string>;
  user: { id: number; login: string };
}

interface BxPageRender {
  site: { name: string; base_url: string; lang: string };
  request: { path: string; query: string; get: Record<string, string> };
  seo: { title: string; description: string | null; h1: string; canonical: string | null; robots: string };
  breadcrumbs: { title: string; url: string | null }[];
  [key: string]: unknown;
}
"#;

const TAIL: &str = r#"
declare const bystrex: {
  /** Subscribe to an event; synchronous handlers are time-limited (50 ms by default). */
  on<E extends keyof BxEvents>(
    event: E,
    handler: (ctx: BxEvents[E] & BxControl) => void | Promise<void>,
  ): void;
  /** An own component (`local/components/<namespace>/<name>/component.js`): the function
   * gets the parameters of the `{{ block("ns:name", …) }}` call and returns `arResult` for
   * the template. Once per file; time-limited like a synchronous handler. */
  component(
    fn: (arParams: Record<string, unknown>) => Record<string, unknown> | Promise<Record<string, unknown>>,
  ): void;
  /** `result_modifier.js` in a component template folder: edits `arResult` before the template —
   * changes the object in place or returns a new one. Once per file. */
  resultModifier(
    fn: (arResult: Record<string, any>, arParams: Record<string, unknown>) => unknown,
  ): void;
  log(...args: unknown[]): void;
  warn(...args: unknown[]): void;
  error(...args: unknown[]): void;
  /** The module the code runs in (`vendor.module`); `null` for site code. */
  module: string | null;
  /** Module settings (`options.toml`): your own without the second argument. Values are strings,
   * checkboxes are `"Y"`/`"N"`. A module reads only its own settings. */
  settings: {
    get(code: string, module?: string): string | null;
    all(module?: string): Record<string, string>;
  };
  admin: {
    /** A module admin page `/bitrix/admin/<vendor>_<module>_<name>.php`: the handler
     * gets the request and returns a list or a form. */
    page(name: string, handler: (request: BxAdminRequest) => unknown): void;
  };
  iblock: {
    /** Result rows (`CIBlockElement::GetList`); with `group: []`, the record count. */
    list<C extends keyof BxIblocks>(params: BxListParams<C>): BxRow[];
    /** The number of records matching the filter. */
    count<C extends keyof BxIblocks>(params: BxListParams<C>): number;
    /** A page of rows with navigation. */
    page<C extends keyof BxIblocks>(params: BxListParams<C>): { rows: BxRow[]; nav: BxNav | null };
    get(id: number): BxElement | null;
    /** Adds an element and returns its ID. A validation error or a handler refusal
     * throws an exception with the Bitrix text (`The name is not entered.<br>`). */
    add<C extends keyof BxIblocks>(fields: BxElementFields<BxIblocks[C]> & { IBLOCK_ID: number }): number;
    /** Changes only the passed fields; `PROPERTY_VALUES` replaces the properties as a whole.
     * `false` means no such element; a validation error throws. */
    update(id: number, fields: BxElementFields): boolean;
    /** Deletes an element; a missing one also gives `true`. A handler refusal throws. */
    delete(id: number): boolean;
  };
  mail: {
    /** A mail event: emails and SMS from the active templates of type `event` are sent from
     * the queue; fields fill the `#FIELD#` macros. Returns the event ID.
     * A module needs `mail = true` in `[permissions]`. */
    send(event: string, fields?: Record<string, string | number | boolean | null>): number;
  };
};
"#;

/// `bystrex.d.ts` text for the project.
pub fn render(project: &Project) -> String {
    let mut out = String::from(HEAD);
    out.push_str("\n/** Element properties by site infoblock codes. */\ninterface BxIblocks {\n");
    for iblock in &project.iblocks {
        let _ = writeln!(
            out,
            "  /** {} */\n  {}: {};",
            comment(&iblock.header.name),
            key(iblock.code()),
            props_name(iblock)
        );
    }
    out.push_str("}\n");
    for iblock in &project.iblocks {
        let _ = writeln!(out, "\ninterface {} {{", props_name(iblock));
        for p in &iblock.properties {
            let _ = writeln!(
                out,
                "  /** {} */\n  {}?: {};",
                comment(&p.name),
                key(&p.code),
                prop_type(p)
            );
        }
        out.push_str("}\n");
    }
    out.push_str(
        "\n/** Site events and their context. The Bitrix counterpart is in the comment. */\ninterface BxEvents {\n",
    );
    for def in EVENTS.iter().filter(|d| enabled(project, d)) {
        let bitrix = if def.bitrix.is_empty() {
            "Bitrix has no counterpart".to_owned()
        } else {
            def.bitrix.join(", ")
        };
        let contour = if is_sync(def.name) {
            "before the action"
        } else {
            "after the response, via the queue"
        };
        let _ = writeln!(
            out,
            "  /** {contour}; {bitrix} */\n  \"{}\": {};",
            def.name,
            ctx_type(def.name)
        );
    }
    out.push_str("}\n");
    out.push_str(TAIL);
    out.push_str(super::dts_compat::BITRIX);
    out
}

pub(crate) fn enabled(project: &Project, def: &EventDef) -> bool {
    match def.module {
        None => true,
        Some(Module::Catalog) => project.config.modules.catalog,
        Some(Module::Shop) => project.config.modules.shop,
    }
}

fn ctx_type(event: &str) -> &'static str {
    match event {
        "before:element.save" => "BxElementSave",
        "after:element.save" => "BxElementSaved",
        "before:element.delete" => "BxElementDelete",
        "after:element.delete" => "BxElementDeleted",
        "before:page.render" => "BxPageRender",
        "after:form.result.add" => "BxFormResult",
        _ => "Record<string, unknown>",
    }
}

fn props_name(iblock: &IblockSchema) -> String {
    let mut name = String::from("BxProps_");
    name.extend(
        iblock
            .code()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }),
    );
    name
}

fn prop_type(p: &PropertySchema) -> String {
    let one = match p.kind {
        PropertyType::Number | PropertyType::Element | PropertyType::Section => "number",
        PropertyType::Bool => "boolean",
        PropertyType::Enum if !p.values.is_empty() => {
            let values: Vec<String> = p.values.iter().map(|v| format!("{v:?}")).collect();
            return wrap(&values.join(" | "), p.multiple);
        }
        _ => "string",
    };
    wrap(one, p.multiple)
}

fn wrap(one: &str, multiple: bool) -> String {
    match (multiple, one.contains('|')) {
        (true, true) => format!("({one})[]"),
        (true, false) => format!("{one}[]"),
        (false, _) => one.to_owned(),
    }
}

/// Object key: an identifier as is, otherwise in quotes.
fn key(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain {
        name.to_owned()
    } else {
        format!("{name:?}")
    }
}

fn comment(text: &str) -> String {
    text.replace("*/", "* /").replace('\n', " ")
}
