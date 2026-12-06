Content sites, import, legacy URLs and redirects, search and faceted filter, plugins, MCP server, admin panel with permissions, template conversion and 1C exchange. An online store: cart, checkout, orders, discounts, YooKassa payments with 54-FZ receipts, CDEK delivery and order export to 1C.

## Installation

Prebuilt builds are Linux-only for now: static binaries with no dependencies.

```bash
curl -fsSL https://raw.githubusercontent.com/bystrex/bystrex/main/install.sh | sh
bystrex init my-site && cd my-site && bystrex dev   # http://127.0.0.1:8080
```

Or by hand: download the archive, check it against `SHA256SUMS` (`sha256sum -c SHA256SUMS --ignore-missing`) and put `bystrex` in a folder on your `PATH`.

| Platform | Archive |
|---|---|
| Linux x86_64 | `x86_64-unknown-linux-musl.tar.gz` |
| Linux ARM64 | `aarch64-unknown-linux-musl.tar.gz` |

On macOS and Windows, install Bystrex from crates.io: `cargo install bystrex-cli --locked` (Rust 1.94+).

## Verifying authenticity

Every release file carries a signed build attestation: GitHub confirms the file was built by this repository's `release.yml` workflow from the tagged commit, with no manual steps.

```bash
gh attestation verify bystrex-v*-x86_64-unknown-linux-musl.tar.gz -R bystrex/bystrex
```

What is in the release: [CHANGELOG.md](https://github.com/bystrex/bystrex/blob/main/CHANGELOG.md).

## MCP

Connect `bystrex mcp --dir /path/to/site` over stdio, or open the `.mcpb` package in a desktop MCP client. In the MCP registry the server is named `io.github.bystrex/bystrex`.
