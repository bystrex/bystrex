# Third-party files in the repository

Frontend library files are kept in the repository as is, with the version and license on the first line, and are embedded in the binary. The site and the admin do not load scripts from third-party CDNs: a swapped file on a CDN does not reach the site, and visitors' addresses are not sent to third parties. The license is checked again whenever the version is updated.

| File | Library | Version | License | Source |
|---|---|---|---|---|
| `crates/bystrex-cli/templates/site/local/templates/main/js/htmx.min.js` | htmx | 2.0.4 | 0BSD | `htmx.org@2.0.4/dist/htmx.min.js` on npm |

The server builds Tailwind CSS from the classes in templates and pages with the [encre-css](https://gitlab.com/encre-org/encre-css) library (MIT); no JavaScript compiler is sent to the browser.

Rust dependencies with exact versions are listed in `Cargo.lock`.
