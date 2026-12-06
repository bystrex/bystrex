---
name: writing-bystrex-sites
description: Builds and changes a Bystrex site — templates, components, pages, menus, infoblock schemas and forms. Use for any change to the site's look or content structure.
---

# Writing a Bystrex site

Bystrex is compatible with 1C-Bitrix in addresses, data, component names and
parameters, but it is not PHP Bitrix. Do not guess an API from Bitrix
documentation or memory: read `AGENTS.md` (its generated block lists this
site's infoblocks, properties and events) and the types in
`local/php_interface/bystrex.d.ts`. Both match the installed `bystrex`.

## Loop

1. Read the sibling files first and follow their patterns.
2. Make the change.
3. Run `bystrex check --json` and fix every error; warnings with a code
   (`BX…`) say what to do.
4. Look at the page with `bystrex dev` or the MCP tool `render_page`.

A task is finished only when `bystrex check` is clean.

## Where things go

- Page wrapper: `local/templates/main/layout.html`.
- Infoblock list and section: `<code>.html`; element: `<code>.element.html`.
- Component template: `components/bx/<component>/.default/template.html` in
  the site template. Call it with `{{ block("bx:iblock.list", iblock="news") }}`.
- An own component: `local/components/<namespace>/<name>/component.js`
  returning `arResult`, with its template next to it.
- Static pages: `pages/` (Markdown or HTML with front matter); menus: `menu/`.
- Infoblock schema: `schema/<code>.toml`. Never edit `*.auto.toml`. Preview a
  schema change with `bystrex schema plan`, apply it with `bystrex schema apply`.

## Templates

- MiniJinja (Jinja2). Output is escaped; `|safe` only for values the core has
  already escaped (`KEY` in `arResult`), never for user input.
- Style with Tailwind classes right in the HTML; the server builds the CSS.
- Do not add scripts from third-party CDNs; put files in the template folder.

## Never

- Edit `data/` by hand: use `bystrex import`, `reindex`, `backup`, the admin.
- Put customers' personal data in fixtures, prompts or external services.
