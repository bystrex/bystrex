# Changelog

The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), versions follow [SemVer](https://semver.org/). Before 1.0, breaking changes may come in any minor version; they are listed under "Changed".

## [0.0.2] - 2026-12-06

### Added

- The shop module: cart, checkout and orders with prices fixed at ordering, discounts, coupons and price rounding; YooKassa payments with 54-FZ receipts, confirmed by asking the provider; CDEK delivery with quotes and pickup points at checkout, parcels from the orders list and status tracking; signed outgoing webhooks; order export to 1C (`type=sale`, CommerceML 2.08); a YML feed and Product JSON-LD; admin pages for orders, discounts, coupons and webhooks.
- Built-in HTTPS with ACME certificates, renewed in the background.
- A page cache for visitors who are not signed in, dropped as soon as data or site files change.
- Agent skills matching the installed version, written into every site.

### Changed

- Uncached pages are served without database round trips: read results are kept in memory while the data is unchanged. The demo home page went from about 550 to about 8,000 requests per second.
- Migrated projects pass `bystrex check`.

## [0.0.1] - 2026-12-01

First release.

### Added

- A content site from files and an SQLite database: infoblocks, sections, elements, properties, reference tables, pages, menus.
- Legacy page URLs, SEF masks as in 1C-Bitrix, a map of 301 redirects.
- Full-text search with Russian morphology and a faceted filter.
- Jinja templates, components, sandboxed JavaScript plugins, `before:*` and `after:*` events.
- An admin panel with the same structure as 1C-Bitrix: users, groups, rights, web forms, proactive protection with an attack filter.
- 1C exchange at the familiar `/bitrix/admin/1c_exchange.php` address.
- Migrating from 1C-Bitrix: `bystrex migrate`, template conversion, plugin drafts, `migrate verify`.
- `bystrex check`, an MCP server for AI agents, server-side Tailwind.
- Prebuilt static builds for Linux x86_64 and ARM64 with build attestations (`gh attestation verify`), `install.sh`, `.mcpb` bundles.
- CI on every change: format, clippy, tests, a build on Rust 1.94, a cargo-deny dependency check; CodeQL and OpenSSF Scorecard.

### Security

- quick-xml 0.42 instead of 0.38 (RUSTSEC-2026-0194, RUSTSEC-2026-0195). 1C file parsing was not affected: attributes are read without duplicate checks, and `NsReader` is not used. Added a test for a tag with tens of thousands of attributes.
- Current versions of argon2 (0.6), getrandom (0.4), tantivy (0.27), base64 (0.23) and zip (9.6); CI actions pinned to their latest commits.

[0.0.2]: https://github.com/bystrex/bystrex/releases/tag/v0.0.2
[0.0.1]: https://github.com/bystrex/bystrex/releases/tag/v0.0.1
