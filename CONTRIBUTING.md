# Contributing to f1

Thanks for helping. Bug reports, data mismatches, docs fixes and code are all welcome.

## Before you start

- For anything larger than a small fix, open an issue first so we can agree on the
  approach.
- Read [AGENTS.md](AGENTS.md) ("Working on this repository"). It holds the rules the
  code follows: crate layering, the output contract and how fixtures work.

## Setup

You need Rust 1.88 or newer.

```sh
git clone https://github.com/josep-audenis/f1-cli
cd f1-cli
cargo run -- next
```

## Rules that CI enforces

- `crates/engine` never depends on clap, comfy-table or any terminal crate, and never
  prints.
- Tests never use the network. Use the recorded fixtures in `fixtures/` or a local mock
  server, and pin the clock with `F1_NOW`.
- A change to a JSON output shape must show up in the `f1 schema` tests. Breaking changes
  bump the `@N` schema version. Exit codes are only ever added, never changed.

## Fixtures

Fixtures are CC BY-NC-SA provider data. Keep them small and never fabricate F1 data;
placeholder values must be obviously fake. Record them with:

```sh
F1_CACHE_DIR=fixtures F1_NOW=2026-12-14T12:00:00Z f1 <command>
```

Please be gentle with the providers while recording. They are free, volunteer-run
services.

## Before you open a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Add an entry under "Unreleased" in [CHANGELOG.md](CHANGELOG.md) for user-visible changes.

## Licence

By contributing you agree that your code is released under the [MIT licence](LICENSE).
