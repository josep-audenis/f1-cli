# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `f1 simulate` and `f1 optimize strategy`: random safety cars and virtual safety cars in
  every run. Rates are fitted on 2023 and 2024 races (48% of 2025 races were predicted to
  have an SC, and 50% did). Laps under them run at the field's pace and stops under them
  cost less. `--safety-cars actual` replays the race's own instead (from race control),
  and `--safety-cars off` turns them off. With random ones, strategies pit under an SC
  when their next stop was due within 16 laps (VSC: 4), calibrated on 2024 and 2025
  races. New `model.safety_cars` in the output.
- `f1 optimize strategy`: screens every strategy of up to 2 stops through the race's
  fitted model, then simulates the best pit laps for each tyre sequence against the
  driver's actual strategy, with the delta and how often each is faster. Also an MCP tool.
- `f1 simulate` and `f1 backtest`: a pace-drift term calibrated on 2024 races, so P10 to
  P90 now holds about 80% of real times (84% on 2025, held out). Strategy deltas are
  unchanged.
- `f1 backtest`: checks `f1 simulate` on a past race by fitting on its start and
  predicting the rest. Results for the 2025 season are in the README.
- `f1 simulate`: run a different pit strategy for a driver in a past race through a
  lap-time model fitted to that race, with P10 / P50 / P90 times against the actual
  strategy. New dependency-free crate `f1-cli-sim`.
- `f1 mcp serve`: every read command as an MCP tool over stdio.
- AGENTS.md recipes for common race questions.
- `f1 replay`: interactive replay of races and sprints, with a track map of estimated car
  positions.
- `f1 dashboard`: the next weekend, the last race and both championships on one screen.
- `f1 telemetry`, `f1 sectors`, `f1 gaps`, `f1 overtakes` and `f1 pace` from OpenF1
  session data (2023 onwards), with sparkline charts in table output.
- `--career`, `f1 compare`, `f1 records`, `f1 laps`, `f1 pitstops` and
  `f1 cache download`.
- Sprint qualifying from OpenF1.
- Schedule, results, qualifying and standings back to 1950, with table, JSON and CSV
  output.

[Unreleased]: https://github.com/josep-audenis/f1-cli/commits/main
