# Contributing

Bug reports, compatibility reports and feature requests are welcome: open an issue from one of the templates.

## An independent implementation

- Do not submit code from proprietary CMSs or paid modules, whole or in fragments. The implementation, SQL, texts, markup and styles in Bystrex are our own.
- The internal database schema is our own and does not reproduce anyone else's.
- Names of the public Bitrix API — classes, methods, functions, constants, events and parameters that site and module code calls — can and should be repeated: a developer should recognize the familiar architecture. The name, signature and documented behavior are repeated; the implementation is our own.
- Test data must not contain real people's personal data.

A pull request that breaks these rules will be closed.

## Code

A pull request is accepted when the checks are green:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check     # vulnerabilities, licenses and sources of dependencies
```

CI runs the same checks on every pull request. A new dependency must come from crates.io, have a permissive license from [deny.toml](deny.toml) and be at least two weeks old.

Code, comments, commit messages and docs are in English. User-facing texts are written in English.

First task? Look for the [good first issue](https://github.com/bystrex/bystrex/labels/good%20first%20issue) label. Have a question about Bitrix compatibility or an idea? Open an issue from a template. Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).

## Security

Security is the project's priority. A new feature is accepted together with an attack test: the test reproduces the abuse — someone else's rights, a forged request, a path with `..` or percent-encoding, a script in HTML — and checks the refusal. All input is treated as untrusted.

Do not write about vulnerabilities in public issues; see [SECURITY.md](SECURITY.md).

## License

By submitting changes you agree to publish them under the [MIT](LICENSE) license.
