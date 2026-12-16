# f1

[![CI](https://github.com/josep-audenis/f1-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/josep-audenis/f1-cli/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![MSRV](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![Data: CC BY-NC-SA 4.0](https://img.shields.io/badge/data-CC%20BY--NC--SA%204.0-lightgrey.svg)](#data-sources-and-licence)

An open-source, local-first Formula 1 toolkit for the terminal. It covers the schedule,
results, qualifying, standings and driver, team and circuit history back to 1950. You get
readable tables, or stable JSON/CSV for scripts and AI agents.

```console
$ f1 results monaco --season 2010
2010 Monaco Grand Prix · Round 6 · Race
 Pos   No   Code   Driver               Team          Grid   Laps   Time/Status   Pts   Fastest lap
───── ──── ────── ──────────────────── ───────────── ────── ────── ───────────── ───── ─────────────
   1    6   WEB    Mark Webber          Red Bull         1     78   1:50:13.355    25
   2    5   VET    Sebastian Vettel     Red Bull         3     78   +0.448         18   1:15.192
   ...
```

> **Status: pre-release (v0.1 in development).** The project name is provisional.
> Telemetry analytics, historical replays and strategy simulation are planned.

## Install

From source, with Rust 1.88 or newer:

```sh
cargo install f1-cli   # once published; until then:
cargo install --git https://github.com/josep-audenis/f1-cli f1-cli
```

Prebuilt binaries for Linux, macOS and Windows will be on GitHub Releases from v0.1.0.

## Commands

| Command | What it shows |
|---|---|
| `f1 next` | The next event and its session times, in your local time |
| `f1 calendar [-s YEAR]` | The season schedule (sprint weekends marked) |
| `f1 standings [-c] [-s YEAR] [-r ROUND]` | Drivers' or constructors' (`-c`) championship |
| `f1 results [EVENT] [-s YEAR] [--sprint]` | Race or sprint classification |
| `f1 qualifying [EVENT] [-s YEAR] [--sprint]` | Q1/Q2/Q3 times, or SQ1/SQ2/SQ3 with `--sprint` (2023 onwards) |
| `f1 driver DRIVER [-s YEAR] [--career]` | Driver profile and season summary, or season-by-season career with totals |
| `f1 team TEAM [-s YEAR] [--career]` | Constructor profile, season summary, drivers, or its whole history |
| `f1 circuit CIRCUIT` (alias `history`) | Circuit information and every race there: winner, grid slot, who started from P1 |
| `f1 compare A B [-s YEAR]` | Season head-to-head of two drivers, race by race |
| `f1 records wins\|pole-starts\|podiums [--teams] [-n N]` | All-time leaders |
| `f1 laps DRIVER [EVENT] [-s YEAR] [--session S]` | One driver's laps: races from 1996; from 2023 every session, with sectors, speed trap and tyres |
| `f1 telemetry DRIVER [EVENT] [--session S] [--lap N] [--vs DRIVER]` | One lap's speed, throttle, brake, gear, RPM and DRS by distance; `--vs` adds the time delta to another driver's lap (2023 onwards) |
| `f1 stints [EVENT] [--session S]` | Tyre stints of every car (2023 onwards) |
| `f1 weather [EVENT] [--session S]` | Air/track temperature, rain and wind through a session (2023 onwards) |
| `f1 race-control [EVENT] [--session S]` | Flags, safety cars, penalties and other race control messages (2023 onwards) |
| `f1 pace D1 [D2 ...] [-e EVENT] [--session S]` | Clean-lap pace and per-stint degradation slope, with sample sizes and method notes (2023 onwards) |
| `f1 simulate [EVENT] --driver D --pit-laps 18,36 [--compounds m,h,h] [--seed N]` | Runs a different pit strategy through a lap-time model fitted to the race: P10 / P50 / P90 times against the actual strategy (2023 onwards). An explanation, not a prediction: random safety cars are drawn (`--safety-cars actual` replays the race's own, `off` turns them off), traffic is not modelled. See [Validation](#validation) |
| `f1 optimize strategy [EVENT] --driver D [--runs N] [--seed N]` | Searches every strategy of up to 2 stops through the same model and simulates the best pit laps for each tyre sequence against the driver's actual strategy. Shows what would have been fastest in clean air, not what a team could have known |
| `f1 backtest [EVENT] [--fit-share 0.6]` | Checks `simulate` on a past race: fits on its start, predicts each finisher's time over the rest, and reports how often the real time fell within P10 to P90 |
| `f1 sectors D1 [D2 ...] [-e EVENT] [--session S]` | Best sectors, ideal lap (sum of best sectors) and speed trap; two drivers add a delta row (2023 onwards) |
| `f1 gaps D1 [D2 ...] [-e EVENT] [--session S]` | Gap to the leader and to the car ahead at the end of every lap, with race position (races and sprints, 2023 onwards) |
| `f1 dashboard` | One screen: the next weekend's sessions in local time with a countdown, the last race's top 10, and both championships. Interactive; needs a terminal |
| `f1 replay [EVENT] [--session S] [--lap N]` | Replay a race or sprint in the terminal: timing tower, gaps, tyres, pit stops, a track map with estimated car positions, race control, weather. With `--lap N`, `-f json`/`csv` or piped output, prints the state after lap N (or the finish) instead (2023 onwards) |
| `f1 overtakes [EVENT] [--session S] [--driver D]` | Overtakes in a race or sprint with made/lost counts per driver; includes position changes from pit stops and penalties (2023 onwards) |
| `f1 pitstops [EVENT] [-s YEAR]` | Pit stops and their durations (2011 onwards) |
| `f1 cache status` / `f1 cache clear` | Inspect or clear the local cache |
| `f1 cache download [-s YEAR]` | Fetch a season for offline use; re-run to resume |
| `f1 schema [KIND]` / `f1 schema --commands` | JSON Schemas of outputs and the command tree |
| `f1 completions SHELL` | Shell completion script (bash, zsh, fish, powershell, elvish) |
| `f1 about` | Version, data sources, licences, cache location |

**Selectors:**

- **`EVENT`**: a round number, `last`, `next`, a circuit id (`monza`), a place, a country
  or part of the race name.
- **`DRIVER`**: a code (`VER`), id (`max_verstappen`), permanent number, surname or name.
- **`TEAM`**: a constructor id (`red_bull`) or name.

Matching is case- and accent-insensitive, and exact matches win. If a selector matches
several things, the command fails and lists them, for example `f1 results usa -s 2025`
matches Miami, Austin and Las Vegas.

**Defaults:**

- Without `--season`, commands use the latest season with a completed race. `calendar`
  uses the current year instead.
- Without `EVENT`, commands use the latest completed event.

## Output for scripts and agents

```sh
f1 standings -f json | jq '.data.entries[] | {code: .driver.code, points}'
f1 results monza -s 2025 -f csv > monza.csv
F1_FORMAT=json f1 driver NOR
```

**Formats:**

- `--format table` is the default. It is meant for humans and its layout may change.
  `laps`, `gaps` and `telemetry` add sparkline charts (`▁▂▃▄▅▆▇█`) in table output only.
- `--format json` and `--format csv` are stable contracts.

**The JSON envelope.** Every JSON output is a single object:

```json
{ "schema": "f1/<kind>@<major>", "meta": { "resolved": [], "sources": [], "generated_at": "", "tool_version": "", "notice": "" }, "data": {} }
```

- `schema` names the payload type and its major version. Breaking changes bump the
  version, and new fields may appear at any time.
- `meta.resolved` shows how defaults and selectors were resolved, for example
  `season = 2026 (default)`.
- `meta.sources` lists every provider document used, with its fetch time and whether it
  came from the cache or was stale.
- `f1 schema <kind>` prints the JSON Schema for each payload.

**Value conventions:**

- Numbers are JSON numbers.
- Durations are integer milliseconds (`*_ms`).
- Timestamps are RFC 3339 UTC.
- Missing values are `null`.

**CSV.** One row per item, with a header row. Some columns are CSV-only (ids, raw status,
milliseconds). Commands without a tabular form reject `-f csv` with exit code 2.

**Streams:**

- stdout carries only the requested data.
- Diagnostics go to stderr (`-v`, `-vv` for more; `-q` for errors only).
- With `-f json`, errors are also JSON on stderr: `{"error": {"code", "message", "exit_code", "candidates"?}}`.

**Colour.** No ANSI codes when stdout is not a terminal, when `NO_COLOR` is set, or with
`--no-color`.

**Exit codes:**

| Code | Meaning |
|---|---|
| 0 | Success. Empty data is not an error. |
| 1 | Internal error (a bug) |
| 2 | Usage error |
| 3 | Selector not found or ambiguous |
| 4 | Provider or network error |
| 5 | `--offline` and the data is not cached |
| 6 | Data not available (e.g. a race not run yet, or outside provider coverage) |

### MCP server

`f1 mcp serve` runs a [Model Context Protocol](https://modelcontextprotocol.io) server on
stdin / stdout, so AI assistants can call `f1` directly. Every read command is a tool
(`results`, `standings`, `pace`, `replay`, ...) that takes the command's own arguments and
returns the same JSON envelope as `--format json`, with its JSON Schema as the output
schema. Errors return the `-f json` error object. The schemas are also resources:
`schema://f1/<kind>` and `schema://f1/commands`.

Not exposed: `dashboard` (interactive), `cache clear` and `cache download`. Global flags
given to `serve` (`--offline`, `--cache-dir`, `--refresh`) apply to every call.

For example, in an MCP client configuration:

```json
{ "mcpServers": { "f1": { "command": "f1", "args": ["mcp", "serve"] } } }
```

## Validation

`f1 simulate` is checked with `f1 backtest`. For each race, the model is fitted on the
first 60% of laps, and each finisher's time over the remaining green-flag laps is
predicted from the strategy they actually ran. The prediction is then compared with what
happened.

The model alone gave ranges that were far too narrow: only 36% to 38% of real times fell
within P10 to P90. Each run now adds a pace drift per lap (mean 0, standard deviation
490 ms) for what the model cannot see: pace management, traffic, track changes. Its size
was fitted on 2024 only, so that 80% of real times fall within P10 to P90. 2025 was held
out to test it.

| Season | Races | Drivers | Within P10 to P90 | Median absolute error | Median P10 to P90 width |
|---|---|---|---|---|---|
| 2024 (fitted) | 16 | 163 | 81% | 7.7 s | 31 s |
| 2025 (held out) | 19 | 226 | **84%** | 7.1 s | 29 s |

Each driver is predicted over the last 17 to 31 laps. Reproduce any race with
`f1 backtest <round> -s <season>` (seed 1, 500 runs).

Races that cannot be tested are excluded and listed with their reasons by `f1 backtest`.
The reasons are: every early stop was under a safety car or VSC (so pit loss cannot be
measured), a late safety car, wet races, and no OpenF1 race session (Las Vegas 2024).

2025 by race:

| Round | Race | Drivers | Within | Median error |
|---|---|---|---|---|
| 2 | China | 16 | 75% | 9.0 s |
| 3 | Japan | 18 | 100% | 3.9 s |
| 4 | Bahrain | 19 | 100% | 5.1 s |
| 5 | Saudi Arabia | 14 | 93% | 3.7 s |
| 7 | Emilia Romagna | 9 | 56% | 10.4 s |
| 8 | Monaco | 5 | 0% | 41.5 s |
| 9 | Spain | 3 | 33% | 16.6 s |
| 11 | Austria | 6 | 100% | 8.2 s |
| 14 | Hungary | 9 | 89% | 6.9 s |
| 15 | Netherlands | 3 | 33% | 17.8 s |
| 16 | Italy | 13 | 92% | 5.0 s |
| 17 | Azerbaijan | 17 | 47% | 13.7 s |
| 18 | Singapore | 9 | 67% | 14.6 s |
| 19 | United States | 16 | 100% | 5.9 s |
| 20 | Mexico City | 11 | 100% | 7.1 s |
| 21 | São Paulo | 16 | 100% | 6.7 s |
| 22 | Las Vegas | 13 | 62% | 5.7 s |
| 23 | Qatar | 13 | 100% | 9.1 s |
| 24 | Abu Dhabi | 16 | 100% | 4.4 s |

What this means:

- **Compare strategies with `delta`, not the times.** The drift is shared by both
  strategies in each run, so it widens each time's range but cancels in their difference.
- **The calibration is an average.** It holds over a season, not at every race. At Monaco,
  drivers managed their pace under the two-stop rule and every prediction missed. Some
  races are too fast or too slow for the model.
- **The drift grows with the number of laps simulated.** It was calibrated on windows of
  17 to 31 laps. Over a full race, the ranges are wider, and that has not been checked.
- **Still not modelled:** traffic and team orders.

### Safety cars

`f1 simulate` and `f1 optimize strategy` draw random safety cars (SC) and virtual safety
cars (VSC) in each run. `--safety-cars actual` replays the race's own instead, and
`--safety-cars off` runs every lap under green. The backtests above run under green only,
because their predicted laps leave neutralised laps out.

The rates come from OpenF1 race control for 2023 and 2024 (45 races):

| | Value |
|---|---|
| SC from lap 1 | 7 of 45 races (16%) |
| SC per green lap after lap 1 | 0.0082 |
| VSC per green lap after lap 1 | 0.0056 |
| Length | SC 2 to 6 laps (median 4), VSC 1 to 3 (median 1.5) |

Checked on 2025 (24 races), which the rates never saw:

- Races with an SC: predicted 48%, observed 50%.
- Races with an SC or VSC: predicted 62%, observed 71%.
- Deployments: 23.4 expected, 30 observed. 2025 was busier than the two seasons before.

**Per-circuit rates were tried and not kept.** Fitted on 2023 and 2024 and scored on 2025,
they predicted no better than one rate for every circuit. Two or three races per circuit
are too few to tell circuits apart. VSCs showed no difference between circuits beyond
chance.

**What an SC changes in a run.**

- **Lap times:** every car runs at the field's pace, whatever its tyres. SC laps take
  1.48 times a green lap and VSC laps 1.11 times. These were measured on 2024 and 2025
  races.
- **Pit stops:** a stop on a neutralised lap costs a share of the green-flag pit loss:
  53% under an SC and 82% under a VSC. Measured against the field on the same laps, over
  2024 and 2025 races: 107 SC stops and 25 VSC stops.
- **Strategies react.** At the start of a random SC, a strategy pits if its next stop was
  due within 16 laps; at a VSC, within 4. In 2024 and 2025 dry races, 75% of drivers
  with a stop to come pitted under a mid-race SC and 25% under a VSC. On green races of
  those seasons, a planned stop falls within 16 and 4 laps of a given lap at those
  shares. Only the next stop moves; later ones keep their laps. On Monza 2025, Norris
  stopping on lap 40 instead of 46 is still about 2.4 s faster at P50. Because a safety
  car often brings both stops onto the same lap, it is faster in 84% of runs rather than
  95%.
- **The race's own neutralisations** are replayed with `--safety-cars actual`, from race
  control messages, the same in every run, and pit laps are kept as given. Red flags
  count as an SC. On Qatar 2025 (SC on
  laps 7 to 10), Piastri stopping on lap 8 instead of laps 24 and 42 comes out 10.5 s
  faster in every run with them, and 1.5 s slower with random ones.

## Caching and offline use

Responses are cached as plain JSON files in your platform cache directory. `f1 about`
shows the path, and `--cache-dir` / `F1_CACHE_DIR` override it.

**How long entries stay fresh:**

- Past seasons are reused for 30 days.
- The current season is re-fetched after 1 hour.

**Flags and failures:**

- `--offline` never touches the network.
- `--refresh` forces a re-fetch.
- If a provider is down, cached data is served with a warning on stderr.

The client stays below provider rate limits and sends an identifying User-Agent.

**Heavier commands.** Most commands need one to three requests. These need more on first use,
then come from the cache:

| Command | Requests |
|---|---|
| `driver --career`, `team --career` | One per season, plus six |
| `records wins`, `records pole-starts` | About 12, cached for a day |
| `records podiums` | About 36, cached for a day |
| `cache download` | About 3 per round; laps are not included |

## Data sources and licence

- [Jolpica F1](https://github.com/jolpica/jolpica-f1) provides schedule, results and
  standings from 1950 onwards.
- [OpenF1](https://openf1.org) provides session data from 2023 onwards: sprint qualifying,
  laps with sectors, stints, weather and race control. Its drivers are mapped to Jolpica's
  ids by car number.
- Both licence their data **CC BY-NC-SA 4.0**, for **non-commercial use**. Data you fetch
  or export with this tool stays under those terms.
- The tool queries providers directly from your machine. There is no server.

The code is MIT-licensed (see [LICENSE](LICENSE)). Recorded test fixtures under
`fixtures/` are provider data and carry their own notice.

## Disclaimer

This is an unofficial project. It is not associated in any way with the Formula 1
companies. F1, FORMULA ONE, FORMULA 1, FIA FORMULA ONE WORLD CHAMPIONSHIP, GRAND PRIX and
related marks are trademarks of Formula One Licensing B.V.

## Development

Contributions are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[code of conduct](CODE_OF_CONDUCT.md). Report security issues as described in
[SECURITY.md](SECURITY.md). Changes are listed in [CHANGELOG.md](CHANGELOG.md).

```sh
cargo test --workspace     # offline: fixtures + local mock servers, never the real APIs
cargo clippy --workspace --all-targets -- -D warnings
```

The workspace has three crates:

- `crates/engine` (`f1-cli-engine`): data, providers, cache and selector resolution. No
  terminal code.
- `crates/cli` (`f1-cli`, binary `f1`): argument parsing and output.
- `crates/sim` (`f1-cli-sim`): lap-time model and Monte Carlo for `f1 simulate`. No I/O
  and no dependencies.

Fixtures are recorded by running the CLI against the real API with the fixture directory
as its cache. Tests pin the clock, so their results do not depend on the date:

```sh
F1_CACHE_DIR=fixtures F1_NOW=2026-12-14T12:00:00Z f1 results monaco -s 2010
```
