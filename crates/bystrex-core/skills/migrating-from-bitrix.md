---
name: migrating-from-bitrix
description: Ports a 1C-Bitrix site to Bystrex — component templates, init.php and custom components — and proves the result with migrate verify. Use when legacy/ or MIGRATION.md exist or the task mentions moving from Bitrix.
---

# Migrating from 1C-Bitrix

PHP is not executed. The old code is translated once and then becomes
ordinary Bystrex code that you finish by hand.

## Material

- `legacy/local/` — a copy of the old site's own code. Read it, never load it.
- `MIGRATION.md` — what has been ported and what is left.
- Do not port the Bitrix core (`/bitrix/`) or purchased modules: only the
  site's own templates and `/local/` code.

## Steps

1. Templates: `bystrex migrate template <component template folder>`. It
   writes a Jinja template and marks what it could not translate with
   `MIGRATE:`. Rewrite each mark, then delete it.
2. Site code: `bystrex migrate plugin init.php` writes a draft
   `local/php_interface/<name>.js`; the original PHP is kept in `//|` lines
   next to each `// MIGRATE:` place. Rewrite the place in JS (see the
   `site-code-and-events` skill) and delete the comment and the `//|` lines.
3. `bystrex check` until no BX806 is left.
4. Prove it: `bystrex migrate verify --old <old site address>` opens every
   old address on the new site and compares titles; add `--sitemap` and
   `--export` to check the sitemap and catalog prices. Exit code 0 means
   nothing is lost; the report is `data/migration-report.html`.
5. Changes made on the old site meanwhile: `bystrex migrate sync`; the last
   run before switching the domain is `--finish`.

Keep behaviour identical to the old site: same addresses, same data, same
component parameters. Improve only after `migrate verify` passes.
