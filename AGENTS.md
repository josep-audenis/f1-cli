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
`f1 overtakes`, `f1 replay`, `f1 simulate`, `f1 optimize strategy` and `f1 backtest`
return `method` notes.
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

## Recipes

Each recipe is a few commands plus arithmetic on fields they return. Add `-f json` to
every command. Over MCP, call the tool of the same name with the same arguments.
Recipes estimate; say so, and pass on the `method` notes and sample sizes.

### Race pace: who was faster in the race?

```sh
f1 pace NOR PIA -e monza -s 2025
```

- Compare `data.drivers[].median_ms` (clean laps only). `data.median_delta_ms` is the
  difference between the first two drivers.
- Report `laps_clean` and `stdev_ms` with it. A delta smaller than about
  `stdev_ms / sqrt(laps_clean)` is not a real difference.
- Pace across different stints mixes tyre compounds. For like with like, compare
  `stints[]` entries with the same `compound`.

### Degradation: whose tyres lasted better?

```sh
f1 pace NOR PIA -e monza -s 2025
```

- Use `data.drivers[].stints[].slope_ms_per_lap` (time lost per lap of tyre age) and
  `slope_stderr_ms`. Compare only stints on the same `compound`.
- Slopes are not fuel-corrected. Fuel burn makes laps faster, so slopes are often
  negative. Compare drivers with each other, not with zero.
- Two slopes differ only if the gap is larger than about twice the combined stderr
  (`sqrt(a² + b²)`). Short stints (`laps` under about 8) have wide stderr. Say so
  rather than rank them.

### Earlier pit stop: would stopping on lap N have helped?

```sh
f1 pitstops monza -s 2025
f1 replay monza -s 2025 --lap 41
f1 pace NOR -e monza -s 2025
```

1. Pit loss: the median of `data.entries[].duration_ms` from `pitstops`. This is
   pit-lane time; one slow stop does not shift a median.
2. Rejoin position after a stop at the end of lap N: in `replay --lap N`, take the
   driver's `gap_to_leader_ms`, add the pit loss, and count the cars whose
   `gap_to_leader_ms` is smaller. Lapped cars (`laps_down` set) have no
   `gap_to_leader_ms` and stay behind in the order.
3. Fresh-tyre gain per lap: the old stint's `median_ms` minus the new stint's
   `median_ms` (from `pace` `stints[]`). Stopping k laps earlier gains roughly k times
   this, minus extra wear over a longer final stint (`slope_ms_per_lap` of the new
   stint × k × laps remaining).
4. State it as an estimate. Traffic after rejoining, safety cars and the rival's
   response are not modelled.
5. Or run it through the fitted model:
   `f1 simulate monza -s 2025 --driver NOR --pit-laps 41`. Compare strategies with
   `delta` and `proposed_faster_share`, which are much sharper than either time. Each
   time's P10 to P90 is calibrated (see the README's Validation section). Random safety
   cars are included (`model.safety_cars`). `--safety-cars actual` replays the race's own
   (listed in `model.safety_cars.actual`): use it for "what if they had stopped under that
   safety car"; pit laps are then kept as given. `--safety-cars off` compares under
   green only. With random ones, strategies pit under an SC when their next stop is
   within 16 laps (VSC: 4), which narrows the gap between plans with nearby stops.
6. To find the best stop rather than test one:
   `f1 optimize strategy monza -s 2025 --driver NOR`. Read `candidates[].delta` and
   `faster_share`. Candidates whose delta ranges overlap are not meaningfully
   different. It uses the whole race, so it shows hindsight, not what the team knew.

### Historical best at a circuit

```sh
f1 circuit monaco
```

- `data.winners[]` is every race at the circuit, newest first, with `driver`, `team`,
  `grid` and `pole_start` (who started from P1).
- Most wins: count by `driver.id` (or `team.id`).
- Pole conversion: the share of entries with `grid == 1`.
- Lap records are not in the data. Do not invent them.

### Time lost in traffic

```sh
f1 gaps PIA -e monza -s 2025
f1 laps PIA monza -s 2025
```

1. Join the two by `lap`.
2. Drop lap 1, laps with `pit_out_lap` true, and the last lap of each `stint` (the
   in-lap).
3. Within each stint, split the laps:
   - dirty air: `interval_ms` under 1000;
   - clean air: `interval_ms` of 2000 or more, or `position` 1.
4. Time lost per lap ≈ dirty median `time_ms` minus clean median `time_ms` (same
   stint). Total ≈ that × the number of dirty laps.
5. Caveats to pass on:
   - Gaps can be a few seconds old (see `method`).
   - Laps under a safety car look slow for other reasons. Check
     `f1 race-control monza -s 2025` and drop those laps.
   - Fewer than about 3 laps on either side is not a result.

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
