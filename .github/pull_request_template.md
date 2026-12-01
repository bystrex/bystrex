<!-- What changes and why. Link the issue: Closes #… -->

## Checks

- [ ] `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` are green
- [ ] The new feature is covered by an attack test: the abuse is reproduced and refused
- [ ] Input is treated as untrusted: HTML is escaped or sanitized, paths are checked after decoding, new admin forms check rights and `sessid`
- [ ] Code, SQL, texts and markup are our own: nothing is copied from other CMSs or paid modules
- [ ] Tests and fixtures hold no real people's personal data
