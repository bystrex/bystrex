# AGENTS.md — for an AI agent working on this site

The site runs on Bystrex: a content management system in Rust, compatible with 1C-Bitrix in addresses, data and 1C exchange. The site is a folder of files; the database (`data/`) is filled by import and the admin.

## Structure

- `bystrex.toml` — site settings, modules.
- `schema/<code>.toml` — an infoblock: `[iblock]` (addresses by Bitrix masks, SEO templates) and `[[property]]`. The core writes `*.auto.toml` — do not edit them.
- `local/templates/main/` — the site template (like `/local/templates/<template>/` in Bitrix); templates refer to it as `{{ SITE_TEMPLATE_PATH }}`, and CSS and images there are served as static files.
- Write Tailwind classes right in HTML and Markdown: the server builds `{{ SITE_TEMPLATE_PATH }}/tailwind.css` from the classes in the template, pages and components; Node.js is not needed. Own colors, fonts and breakpoints go in `local/templates/main/tailwind.toml`; the name `tailwind.css` in the template folder is reserved.
- `local/templates/main/layout.html` — the wrapper of every page (the equivalent of `header.php` + `footer.php`). `bystrex migrate template <template folder>` moves the old site template: rewrite the `{# MIGRATE: … #}` places in `layout.html` by hand.
- `local/templates/main/<code>.html` — an infoblock list and section, `<code>.element.html` — an element.
- `local/templates/main/components/bx/<component>/.default/template.html` — component templates, called as `{{ block("bx:iblock.list", iblock="news", limit=5) }}` (`bitrix:` is a synonym of `bx:`). In edit mode `{{ edit_area(item) }}` puts "Edit" and "Delete" buttons next to an element, `{{ edit_area(iblock) }}` puts "Add element"; visitors get an empty string.
- `local/templates/main/search.html` — the search page, `search.title.html` — the hint under the search field (the reply to `?ajax_call=y&q=…`).
- `local/php_interface/*.js` — site code (the equivalent of `init.php`): `AddEventHandler`, `CIBlockElement.GetList`, `COption` or `bystrex.*`; types are in `local/php_interface/bystrex.d.ts`. An old `init.php` is ported like this: `bystrex migrate plugin init.php` writes a draft with `// MIGRATE:` comments and the original PHP in `//|` lines; rewrite each place in JS and delete the comment (`bystrex check` reports the rest as BX806). PHP is not executed on the site.
- `local/modules/<vendor>.<module>/` — third-party modules, installed with `bystrex module add`.
- `local/components/<namespace>/<name>/component.js` — an own component: `bystrex.component(async (arParams) => ({ ITEMS: … }))` returns `arResult`; the template is `templates/.default/template.html` next to it (or `components/<namespace>/<name>/.default/template.html` in the site template, which takes precedence). Call it as `{{ block("acme:promo", COUNT="3") }}`. The `bx` and `bitrix` namespaces belong to the core.
- `result_modifier.js` next to a component's `template.html` — `bystrex.resultModifier((arResult, arParams) => { … })` edits `arResult` before the template, like `result_modifier.php`.
- `legacy/local/` — a copy of the old site's code from the import (`code` records): a reference for the migration; the site neither loads nor executes it. What has been moved and what is left is in `MIGRATION.md`.
- `pages/` — static pages in Markdown or HTML with front matter (`title`, `description`, `legacy_path`).
- `menu/<name>.toml` — menus.
- `bx:news.list` and `bx:news.detail` — components with data shaped as in 1C-Bitrix: parameters as in Bitrix components (`IBLOCK_ID` — a number or code, `NEWS_COUNT`, `FIELD_CODE`, `PROPERTY_CODE`, `ELEMENT_CODE`…), with `arResult` and `arParams` in the template. `KEY` is already escaped (output it with `|safe`), `~KEY` is the original value (output it as is, Jinja escapes it).
- `bx:main.share` — "share" links (`PAGE_URL`, `PAGE_TITLE`, `HANDLERS`, `HIDE`, `ALIGN`); the built-in card shows it with `USE_SHARE="Y"`. The address is completed with the site's `base_url`, the panel is a `<details>` without scripts.
- `forms/<code>.toml` — web forms: `[[field]]` fields (`code`, `title`, `type`, `required`, `options`); output with `{{ block("bx:form", name="<code>") }}`. Results go to the database, the message is the `FORM_FILLING_<CODE>` mail event, the handler is `bystrex.on("after:form.result.add", …)`.

Templates are MiniJinja (Jinja2 syntax). Page variables: `site`, `seo`, `breadcrumbs`; an infoblock has `iblock`, `elements`, `sections`, `section`, `pagination`, `filter`; an element has `element`, `section`.

## Skills

Read the matching skill in `.agents/skills/` before the work; they are written by the installed `bystrex` and describe exactly this version. Do not guess APIs from PHP Bitrix or other CMSs.

- `writing-bystrex-sites` — templates, components, pages, schemas, forms.
- `site-code-and-events` — `local/php_interface/*.js`, events, `CIBlockElement`.
- `migrating-from-bitrix` — `migrate template`, `migrate plugin`, `migrate verify`, `migrate sync`.

## How to check your work

```bash
bystrex check          # errors with file, line and hint; non-zero exit code on errors
bystrex check --json   # the same for an agent
bystrex dev            # server that reloads when files change
```

A task is not finished until `bystrex check` is clean.

## Rules

- Do not touch `data/` by hand: the database and index change through `bystrex import`, `bystrex reindex`, `bystrex backup` / `bystrex restore` (with the server stopped) and the admin.
- Do not port the Bitrix core code (`/bitrix/`) or purchased modules — only the site's own code (templates, `/local/`).
- Do not send customers' personal data to external services.
