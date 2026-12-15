## What and why

<!-- What does this change, and which issue does it close? -->

## Checklist

- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` pass
- [ ] Tests use fixtures or a local mock server, never the network
- [ ] JSON shape changes are reflected in the `f1 schema` tests (breaking changes bump `@N`)
- [ ] User-visible changes are in CHANGELOG.md under "Unreleased"
