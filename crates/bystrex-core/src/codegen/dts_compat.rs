//! 1C-Bitrix style API types for `bystrex.d.ts`: the same names and signatures
//! that `init.php` code calls, on top of `bystrex.*`.

pub(super) const BITRIX: &str = r#"
/** An application exception: `APPLICATION.GetException()`. */
interface CApplicationException {
  readonly msg: string;
  readonly id: string | false;
  GetString(): string;
  GetID(): string | false;
}

/** `$APPLICATION`: the refusal text for `OnBefore…` handlers. */
declare const APPLICATION: {
  ThrowException(msg: string, id?: string | false): void;
  GetException(): CApplicationException | false;
  ResetException(): void;
};

/** Fields that the `OnAfterIBlockElementAdd` and `Update` handlers get. */
type BxAfterSaveFields = BxElementFields & { ID: number | false; RESULT: number | false; RESULT_MESSAGE: string };

/** Bitrix events accepted by `AddEventHandler`, and the handler argument. */
interface BxBitrixEvents {
  OnBeforeIBlockElementAdd: BxElementFields & { IBLOCK_ID?: number };
  OnBeforeIBlockElementUpdate: BxElementFields & { IBLOCK_ID?: number; ID?: number };
  OnAfterIBlockElementAdd: BxAfterSaveFields;
  OnAfterIBlockElementUpdate: BxAfterSaveFields;
  OnBeforeIBlockElementDelete: number;
  OnAfterIBlockElementDelete: BxElementDeleted["fields"];
}

/** Subscription, as `AddEventHandler("iblock", "OnBeforeIBlockElementAdd", fn)`.
 * Returning `false` from an `OnBefore…` handler cancels the action; the text goes through
 * `APPLICATION.ThrowException`. `sort` is accepted; handlers run in subscription order. */
declare function AddEventHandler<E extends keyof BxBitrixEvents>(
  module: string,
  event: E,
  handler: (arFields: BxBitrixEvents[E]) => boolean | void | Promise<boolean | void>,
  sort?: number,
): void;

/** A query result, as `CIBlockResult` / `CDBResult`. */
declare class CIBlockResult {
  arResult: BxRow[];
  NavPageCount: number;
  NavPageNomer: number;
  NavRecordCount: number;
  /** The next row or `false`. */
  Fetch(): BxRow | false;
  /** A row for output: values are escaped, the originals are in `~KEY`. */
  GetNext(): BxRow | false;
  SelectedRowsCount(): number;
}

/** `CIBlockElement`: querying and writing elements. */
declare class CIBlockElement {
  /** The error text of the last `Add` or `Update`. */
  LAST_ERROR: string;
  /** With `arGroupBy = []` returns the record count. */
  static GetList(
    arOrder?: Record<string, string | number[]>,
    arFilter?: Record<string, unknown>,
    arGroupBy?: string[] | false,
    arNavStartParams?: BxListParams["nav"] | false,
    arSelectFields?: string[],
  ): CIBlockResult;
  static GetByID(id: number): CIBlockResult;
  /** `false` means a handler refusal; the text is in `APPLICATION.GetException()`. */
  static Delete(id: number): boolean;
  /** The new element ID or `false`; the error text is in `LAST_ERROR`. */
  Add(arFields: BxElementFields & { IBLOCK_ID: number }): number | false;
  Update(id: number, arFields: BxElementFields): boolean;
}

/** Module settings, as `COption`. */
declare const COption: {
  GetOptionString(module: string, name: string, def?: string): string;
  GetOptionInt(module: string, name: string, def?: number): number;
};

/** Mail events, as `CEvent`: the message is sent from the queue. Bystrex has one site, so `lid` is ignored. */
declare const CEvent: {
  /** The event ID in the queue. */
  Send(event: string, lid: string | string[], arFields: Record<string, unknown>): number;
  SendImmediate(event: string, lid: string | string[], arFields: Record<string, unknown>): "Y";
};

declare const CModule: {
  /** The module is enabled: a core one (`iblock`, `catalog`, `sale`) or an installed `vendor.module`. */
  IncludeModule(id: string): boolean;
};

/** Currencies, as `CCurrency`: available when the “Catalog” module is on. */
declare const CCurrency: {
  /** The base currency code: `RUB`. */
  GetBaseCurrency(): string;
};

/**
 * Conversion at the rates for a date (`YYYY-MM-DD` or `DD.MM.YYYY`, empty means today).
 * The core computes it without loss of precision; no rate or currency gives `0`.
 */
declare const CCurrencyRates: {
  ConvertCurrency(sum: number | string, from: string, to: string, date?: string): number;
  GetConvertFactor(from: string, to: string, date?: string): number;
  GetConvertFactorEx(from: string, to: string, date?: string): number;
};

declare const CCurrencyLang: {
  /** A price in the currency format: `1 234,50 ₽`; without the template, only the number. An unknown currency gives `""`. */
  CurrencyFormat(price: number | string, currency: string, useTemplate?: boolean): string;
};

/** The D7 namespace. */
declare const Bitrix: {
  Main: {
    Loader: { includeModule(id: string): boolean };
    Mail: {
      Event: {
        send(data: { EVENT_NAME: string; LID?: string; C_FIELDS?: Record<string, unknown> }): {
          isSuccess(): boolean;
          getId(): number;
          getErrorMessages(): string[];
        };
      };
    };
    EventManager: {
      getInstance(): {
        addEventHandler<E extends keyof BxBitrixEvents>(
          module: string,
          event: E,
          handler: (arFields: BxBitrixEvents[E]) => boolean | void | Promise<boolean | void>,
          includeFile?: unknown,
          sort?: number,
        ): void;
      };
    };
    Config: { Option: { get(module: string, name: string, def?: string): string } };
  };
  Currency: { CurrencyManager: { getBaseCurrency(): string } };
};
"#;
