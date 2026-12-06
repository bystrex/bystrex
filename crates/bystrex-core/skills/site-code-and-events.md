---
name: site-code-and-events
description: Writes site code in local/php_interface/*.js — event handlers, CIBlockElement queries, options — the Bystrex replacement for init.php. Use when behaviour, not markup, has to change.
---

# Site code and events

Site code is JavaScript in `local/php_interface/*.js` with `// @ts-check` at
the top. It runs in a sandbox: no file system, no network unless the core
offers it. A failing handler is logged and does not take the site down.

## Types first

`local/php_interface/bystrex.d.ts` is generated for this site: events with
their payloads, infoblock codes and property codes. If a name is not there, it
does not exist here — do not invent it from Bitrix.

## Events

Subscribe with `bystrex.on(event, fn)` or the Bitrix way,
`AddEventHandler(module, BitrixEvent, fn)`; the table in `AGENTS.md` maps
the names.

- `before:*` and `calc:*` run before the action and may change or cancel it.
- `after:*` run after the response, through the queue, at least once: make
  them safe to repeat.

## Data

- `bystrex.iblock.list/count/page/get/add/update/delete`, or
  `CIBlockElement.GetList/GetByID/Add/Update/Delete` with Bitrix arguments,
  filter syntax and row shape.
- Money is an integer in minor units with a currency code; never a float.

## Check

`bystrex check` compiles every plugin (BX801/BX802) and reports unported
places (BX806). Fix them all before finishing.
