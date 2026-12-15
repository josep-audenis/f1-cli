# AGENTS.md

This file is for AI agents. It covers two things: **using** the `f1` CLI as a tool, and
**working on** this repository.

## Using the CLI as a tool

**Get JSON, not tables.** Pass `--format json`, or set `F1_FORMAT=json` once. Table
output is for humans and can change.

**Discover commands instead of guessing:**

- `f1 schema --commands` prints every command, flag, accepted value, output kind and exit
  code, as JSON.
- `f1 schema <kind>` prints the JSON Schema of one output, e.g. `f1 schema results`.

**Read the envelope.** Every result has this shape:

```
{ "schema": "f1/<kind>@1", "meta": {...}, "data": {...} }
```

- `meta.resolved` says which season and event a default or selector resolved to.
- `meta.sources` says where the data came from and whether it was cached or stale.

**Selectors:**

- Events: a round number, `last`, `next`, a circuit id (`monza`), a place, a country or a
  race name.
- Drivers: a code (`VER`), id, number or surname.
- Teams: an id (`red_bull`) or name.
- Sessions (`--session`): `fp1`, `fp2`, `fp3`, `sprint-qualifying` (`sq`), `sprint`,
  `qualifying` (`q`), `race` (default).

**Analytics carry their method.** `f1 pace`, `f1 sectors`, `f1 telemetry`, `f1 gaps`,
`f1 overtakes` and `f1 replay` return `method` notes.
`pace` also gives sample sizes (`laps_clean`) and uncertainty (`stdev_ms`,
`slope_stderr_ms`). Pass these on with the numbers. Slopes are not fuel-corrected.
Telemetry distance is integrated from speed, so it is approximate. OpenF1 overtakes
include position changes from pit stops and penalties.

**MCP.** `f1 mcp serve` exposes every read command as an MCP tool over stdio. Tool
results are the same envelopes as `--format json`.

**`f1 dashboard` is for humans only** and exits 2 outside a terminal. Use `f1 next`,
`f1 results` and `f1 standings` instead.

**Replay is interactive only in a terminal.** For the state of a race after lap N, use
`f1 replay EVENT --lap N -f json`. Its gaps come from lap timing and are good to about
0.2 s; use `f1 gaps` when you need published intervals.

**Exit codes:**

| Code | Meaning | What to do |
|---|---|---|
| 0 | OK | Empty `data` is not an error. |
| 2 | Bad usage | Fix the command. |
| 3 | Selector not found or ambiguous | Read `error.candidates` in the stderr JSON and retry with one of them. |
| 4 | Provider or network error | |
| 5 | Offline and the data is not cached | |
| 6 | Data does not exist | E.g. the race has not been run, or it is outside provider coverage. |
| 1 | Bug | |

**Values:**

- Durations are integer milliseconds (`*_ms`).
- Timestamps are UTC.
- Missing values are `null`.

**Be gentle with providers.** They are free, volunteer-run services. Jolpica allows about
500 requests per hour. Prefer one filtered command over loops, and do not use `--refresh`
unless the data is known to be stale. `--career`, `records` and `cache download` make
many requests on first use (see the README); run them once and reuse the cache.

**Licence.** Data is CC BY-NC-SA 4.0 and for non-commercial use only. Keep the
attribution (`meta.notice`) when you pass data on.

**Example.** "Who won the 2010 Monaco GP, and from which grid slot?"

```sh
f1 results monaco -s 2010 -f json | jq '.data.entries[0] | {driver: .driver.id, grid}'
```

## Working on this repository

**Layering:**

- `crates/engine` must never depend on clap, comfy-table or any terminal crate, and must
  never print. CI enforces this.
- Provider wire types (DTOs) stay inside `providers/<name>/`.
- Consumers only see `model` types wrapped in `Sourced<T>`.

**Tests never use the network.** Use the recorded fixtures in `fixtures/` (offline mode)
or a local mock server. The clock is pinned with `F1_NOW`.

**Fixtures:**

- Fixtures are CC BY-NC-SA provider data. Keep them small. Record them with
  `F1_CACHE_DIR=fixtures F1_NOW=2026-12-14T12:00:00Z f1 <command>`.
- Never fabricate F1 data. Placeholder values must be obviously fake.

**Output contract:**

- A change to a JSON shape shows up in the `f1 schema` tests.
- Breaking changes bump the `@N` schema version.
- Exit codes are only ever added, never changed.

**Before every commit:**

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

**Secrets.** Never log credentials, and redact `Authorization` headers.
