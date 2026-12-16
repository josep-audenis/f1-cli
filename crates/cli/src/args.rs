//! Command-line definition. Also the source of `f1 schema --commands`.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use f1_cli_engine::SeasonSel;
use f1_cli_engine::model::SessionKind;

pub const DATA_NOTICE: &str = "\
Data: Jolpica F1 (https://github.com/jolpica/jolpica-f1) and OpenF1 (https://openf1.org),
CC BY-NC-SA 4.0, non-commercial use.
Unofficial project, not associated with the Formula 1 companies. F1 and FORMULA 1 are
trademarks of Formula One Licensing B.V.";

#[derive(Debug, Parser)]
#[command(
    name = "f1",
    version,
    about = "Formula 1 data in your terminal: schedule, results, standings",
    long_about = "Formula 1 data in your terminal: schedule, results and standings, as tables \
                  for humans or as versioned JSON / CSV for scripts and AI agents.\n\n\
                  Agents: use --format json and see `f1 schema --commands`.",
    after_help = DATA_NOTICE,
    propagate_version = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Cmd,
}

#[derive(Debug, Clone, Args)]
pub struct Global {
    /// Output format. Table is for humans; json and csv are stable contracts.
    #[arg(short, long, global = true, value_enum, env = "F1_FORMAT", default_value_t = Format::Table)]
    pub format: Format,

    /// Never use the network; fail with exit code 5 when data is not cached.
    #[arg(long, global = true, env = "F1_OFFLINE")]
    pub offline: bool,

    /// Ignore cache freshness and re-fetch.
    #[arg(long, global = true, conflicts_with = "offline")]
    pub refresh: bool,

    /// Disable colours (also honoured: NO_COLOR, non-terminal output).
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Cache directory [default: platform cache dir].
    #[arg(long, global = true, env = "F1_CACHE_DIR", value_name = "PATH")]
    pub cache_dir: Option<PathBuf>,

    /// More diagnostics on stderr (-v info, -vv debug, -vvv trace).
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Only errors on stderr.
    #[arg(short, long, global = true, conflicts_with = "verbose")]
    pub quiet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Table,
    Json,
    Csv,
}

#[derive(Debug, Args)]
pub struct SessionArg {
    /// Session of the weekend [default: race].
    #[arg(long, value_name = "SESSION")]
    pub session: Option<SessionValue>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SessionValue {
    Fp1,
    Fp2,
    Fp3,
    #[value(alias = "sq")]
    SprintQualifying,
    Sprint,
    #[value(alias = "q")]
    Qualifying,
    Race,
}

impl SessionArg {
    pub fn sel(&self) -> Option<SessionKind> {
        self.session.map(|s| match s {
            SessionValue::Fp1 => SessionKind::Fp1,
            SessionValue::Fp2 => SessionKind::Fp2,
            SessionValue::Fp3 => SessionKind::Fp3,
            SessionValue::SprintQualifying => SessionKind::SprintQualifying,
            SessionValue::Sprint => SessionKind::Sprint,
            SessionValue::Qualifying => SessionKind::Qualifying,
            SessionValue::Race => SessionKind::Race,
        })
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RecordArg {
    Wins,
    PoleStarts,
    Podiums,
}

#[derive(Debug, Args)]
pub struct SeasonArg {
    /// Season year, or "current" [default depends on the command].
    #[arg(short, long, value_name = "YEAR", value_parser = parse_season)]
    pub season: Option<SeasonSel>,
}

impl SeasonArg {
    pub fn sel(&self) -> SeasonSel {
        self.season.unwrap_or(SeasonSel::Default)
    }
}

fn parse_season(s: &str) -> Result<SeasonSel, String> {
    if s.eq_ignore_ascii_case("current") {
        return Ok(SeasonSel::Current);
    }
    match s.parse::<u16>() {
        Ok(y) if (1950..=2100).contains(&y) => Ok(SeasonSel::Year(y)),
        _ => Err(format!(
            "expected a year from 1950 or \"current\", got {s:?}"
        )),
    }
}

#[derive(Debug, Subcommand)]
pub enum Cmd {
    /// Next event and its session times, in local time.
    Next,

    /// Season schedule [default season: current year].
    Calendar {
        #[command(flatten)]
        season: SeasonArg,
    },

    /// Drivers' (or constructors') championship standings.
    #[command(
        after_help = "Examples:\n  f1 standings\n  f1 standings --constructors --season 2010\n  f1 standings -s 2025 --round 10 -f json"
    )]
    Standings {
        /// Constructors' championship instead of drivers'.
        #[arg(short, long)]
        constructors: bool,
        #[command(flatten)]
        season: SeasonArg,
        /// Standings after this round [default: latest].
        #[arg(short, long)]
        round: Option<u8>,
    },

    /// Race (or sprint) classification.
    #[command(
        after_help = "EVENT: round number, last, next, circuit id, place, country or race name.\n\nExamples:\n  f1 results\n  f1 results monaco --season 2010\n  f1 results china -s 2025 --sprint -f csv"
    )]
    Results {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        /// Sprint race instead of the grand prix.
        #[arg(long)]
        sprint: bool,
    },

    /// Qualifying classification with Q1/Q2/Q3 times.
    #[command(
        after_help = "Examples:\n  f1 qualifying monaco -s 2010\n  f1 qualifying china -s 2025 --sprint   (sprint qualifying, 2023 onwards)"
    )]
    Qualifying {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        /// Sprint qualifying (SQ1/SQ2/SQ3) instead of grand prix qualifying.
        #[arg(long)]
        sprint: bool,
    },

    /// Driver profile and season summary.
    #[command(after_help = "DRIVER: code (NOR), id (norris), number, surname or name.")]
    Driver {
        driver: String,
        #[command(flatten)]
        season: SeasonArg,
        /// Season-by-season record and career totals. The season only picks whose
        /// drivers to match against (use an old season for retired drivers).
        #[arg(long)]
        career: bool,
    },

    /// Constructor profile, season summary and drivers.
    Team {
        /// Constructor id (ferrari, red_bull) or name.
        team: String,
        #[command(flatten)]
        season: SeasonArg,
        /// Season-by-season record and all-time totals.
        #[arg(long)]
        career: bool,
    },

    /// Season head-to-head of two drivers, race by race.
    #[command(after_help = "Examples:\n  f1 compare NOR PIA\n  f1 compare senna prost -s 1989")]
    Compare {
        /// Driver selector.
        a: String,
        /// Driver selector.
        b: String,
        #[command(flatten)]
        season: SeasonArg,
    },

    /// All-time leaders in wins, pole starts or podiums.
    #[command(after_help = "Examples:\n  f1 records wins\n  f1 records podiums --teams -n 10")]
    Records {
        what: RecordArg,
        /// Count per team instead of per driver.
        #[arg(long)]
        teams: bool,
        /// Show the top N (ties at the cut are kept). 0 shows all.
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },

    /// One driver's laps: times, positions; from 2023 also sectors, speed trap and tyres.
    #[command(
        after_help = "Coverage: races from 1996; every session from 2023 (OpenF1).\n\nExamples:\n  f1 laps VER\n  f1 laps webber monaco -s 2010\n  f1 laps NOR monza -s 2025 --session qualifying"
    )]
    Laps {
        /// Driver selector.
        driver: String,
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// One lap's car telemetry: speed, throttle, brake, gear, RPM, DRS by distance
    /// (2023 onwards). With --vs, the time delta to another driver's lap.
    #[command(
        after_help = "The table shows a summary; every sample is in --format json or csv.\n\nExamples:\n  f1 telemetry NOR monza -s 2025\n  f1 telemetry LEC monza -s 2025 --session q --vs NOR\n  f1 telemetry VER -s 2025 --lap 12 -f csv"
    )]
    Telemetry {
        /// Driver selector.
        driver: String,
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Lap number [default: the driver's fastest timed lap].
        #[arg(long)]
        lap: Option<u32>,
        /// Compare with this driver's lap (same --lap, or their fastest).
        #[arg(long, value_name = "DRIVER")]
        vs: Option<String>,
    },

    /// Tyre stints of every car in a session (2023 onwards).
    Stints {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Weather through a session: air and track temperature, rain, wind (2023 onwards).
    Weather {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Race control messages: flags, safety cars, penalties, track limits (2023 onwards).
    RaceControl {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Clean-lap pace and tyre degradation per driver, with method notes (2023 onwards).
    #[command(
        after_help = "Clean laps exclude lap 1, in/out laps, safety car / VSC / red flag laps and laps\nslower than 107% of the driver's best. Not fuel-corrected. See `method` in the JSON.\n\nExamples:\n  f1 pace NOR PIA\n  f1 pace LEC HAM -e monza -s 2025\n  f1 pace VER -e china -s 2025 --session sprint"
    )]
    Pace {
        /// Driver selectors (two give a median delta).
        #[arg(required = true)]
        drivers: Vec<String>,
        /// Event selector [default: last].
        #[arg(short, long)]
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Simulate a different pit strategy for a driver in a past race (2023 onwards).
    #[command(
        after_help = "Fits a lap-time model (driver pace, compound offset and wear, fuel) to the race's clean\nlaps, then runs the driver's actual strategy and the proposed one through it. Prints\nP10 / P50 / P90 times and how often the proposed strategy is faster. An explanation of\nwhat happened, not a prediction: no safety cars or traffic. See `method` in the JSON.\n\nExamples:\n  f1 simulate monza -s 2025 --driver NOR --pit-laps 40\n  f1 simulate monza -s 2025 --driver PIA --pit-laps 20,40 --compounds medium,hard,soft"
    )]
    Simulate {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Driver selector.
        #[arg(short, long)]
        driver: String,
        /// Stop at the end of these laps, e.g. 18,36 (none: no stop).
        #[arg(long, value_delimiter = ',', value_name = "LAPS")]
        pit_laps: Vec<u32>,
        /// Compound per stint, e.g. medium,hard or m,h [default: the driver's own, when
        /// the stop count matches].
        #[arg(long, value_delimiter = ',', value_name = "COMPOUNDS")]
        compounds: Option<Vec<String>>,
        /// Monte Carlo runs.
        #[arg(long, default_value_t = 2000)]
        runs: u32,
        /// Random seed; the same seed gives the same result.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Safety cars: drawn at random in every run, the race's own, or none.
        #[arg(long, value_name = "MODE", default_value = "random")]
        safety_cars: SafetyCarsValue,
    },

    /// Search for the fastest strategy through the race's model (2023 onwards).
    Optimize {
        #[command(subcommand)]
        target: OptimizeCmd,
    },

    /// Check `simulate` on a past race: fit on its start, predict the rest (2023 onwards).
    #[command(
        after_help = "Fits the simulate model to the first part of the race only, predicts each finisher's\ntime over the rest from the strategy they actually ran, and compares. About 80% of\ndrivers within P10 to P90 means the spread is honest. See `method` in the JSON.\n\nExamples:\n  f1 backtest monza -s 2025\n  f1 backtest monza -s 2025 --fit-share 0.5"
    )]
    Backtest {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Share of the race distance to fit on; the rest is predicted.
        #[arg(long, default_value_t = 0.6)]
        fit_share: f64,
        /// Monte Carlo runs per driver.
        #[arg(long, default_value_t = 500)]
        runs: u32,
        /// Random seed; the same seed gives the same result.
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },

    /// Best sectors, ideal lap and speed trap per driver (2023 onwards).
    #[command(
        after_help = "The ideal lap sums the three best sectors, possibly from different laps. Two\ndrivers add a delta row (first minus second).\n\nExamples:\n  f1 sectors NOR PIA\n  f1 sectors LEC HAM -e monza -s 2025 --session q"
    )]
    Sectors {
        /// Driver selectors (two give a delta).
        #[arg(required = true)]
        drivers: Vec<String>,
        /// Event selector [default: last].
        #[arg(short, long)]
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Gap to the leader and to the car ahead at the end of each lap (2023 onwards).
    #[command(
        after_help = "Races and sprints only. Gaps are sampled about every 4 s, so a lap's value can be\nup to about 4 s old. See `method` in the JSON.\n\nExamples:\n  f1 gaps NOR\n  f1 gaps NOR PIA -e monza -s 2025\n  f1 gaps VER -e china -s 2025 --session sprint"
    )]
    Gaps {
        /// Driver selectors.
        #[arg(required = true)]
        drivers: Vec<String>,
        /// Event selector [default: last].
        #[arg(short, long)]
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
    },

    /// Overtakes in a race or sprint, with a made/lost count per driver (2023 onwards).
    #[command(
        after_help = "OpenF1 counts every position exchange, including those from pit stops and\npenalties, and its data may be incomplete. See `method` in the JSON.\n\nExamples:\n  f1 overtakes\n  f1 overtakes monza -s 2025 --driver LEC\n  f1 overtakes china -s 2025 --session sprint"
    )]
    Overtakes {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Only overtakes made or lost by this driver.
        #[arg(short, long)]
        driver: Option<String>,
    },

    /// The next weekend, the last race and both championships on one screen (interactive).
    #[command(
        after_help = "Needs a terminal. For scripts, use `f1 next`, `f1 results` and `f1 standings`."
    )]
    Dashboard,

    /// Replay a race or sprint: timing tower, tyres, race control, weather (2023 onwards).
    #[command(
        after_help = "Interactive in a terminal: space pause, + / - speed, left / right previous / next lap,\nup / down select, home restart, q quit. With --lap, -f json / csv, or when output is not a\nterminal, prints one frame instead (after lap N, or the finish).\n\nExamples:\n  f1 replay\n  f1 replay monza -s 2025\n  f1 replay monza -s 2025 --lap 20 -f json"
    )]
    Replay {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Print the frame after this lap instead of replaying.
        #[arg(long)]
        lap: Option<u32>,
    },

    /// Pit stops of a race (2011 onwards).
    Pitstops {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
    },

    /// Circuit information and every race there: winner, grid, who started from P1.
    #[command(visible_alias = "history")]
    Circuit {
        /// Circuit id (monza), place, country or name.
        circuit: String,
    },

    /// Inspect or clear the local cache.
    Cache {
        #[command(subcommand)]
        action: CacheCmd,
    },

    /// JSON Schemas of outputs, or the full command tree (always JSON).
    Schema {
        /// Output kind, e.g. "standings.drivers". Omit to list kinds.
        kind: Option<String>,
        /// Print the command tree (commands, flags, values, output kinds) instead.
        #[arg(long, conflicts_with = "kind")]
        commands: bool,
    },

    /// Serve the read commands as tools for AI assistants (Model Context Protocol).
    Mcp {
        #[command(subcommand)]
        action: McpCmd,
    },

    /// Shell completion script.
    Completions { shell: clap_complete::Shell },

    /// Version, data sources, licences and cache location.
    About,
}

#[derive(Debug, Subcommand)]
pub enum McpCmd {
    /// Run the MCP server on stdin / stdout. Global flags (--offline, --cache-dir, --refresh)
    /// apply to every tool call.
    Serve,
}

#[derive(Debug, Subcommand)]
pub enum OptimizeCmd {
    /// The fastest pit strategies for one driver, against the one they ran.
    #[command(
        after_help = "Screens every strategy of up to 2 stops through the simulate model, then simulates the\nbest pit laps for each tyre sequence against the driver's actual strategy. Fitted on\nthe race itself: it finds what would have been fastest in clean air, not what a team\ncould have known. See `method` in the JSON.\n\nExamples:\n  f1 optimize strategy monza -s 2025 --driver NOR\n  f1 optimize strategy monza -s 2025 -d LEC --runs 5000"
    )]
    Strategy {
        /// Event selector [default: last].
        event: Option<String>,
        #[command(flatten)]
        season: SeasonArg,
        #[command(flatten)]
        session: SessionArg,
        /// Driver selector.
        #[arg(short, long)]
        driver: String,
        /// Monte Carlo runs.
        #[arg(long, default_value_t = 2000)]
        runs: u32,
        /// Random seed; the same seed gives the same result.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// Safety cars: drawn at random in every run, the race's own, or none.
        #[arg(long, value_name = "MODE", default_value = "random")]
        safety_cars: SafetyCarsValue,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SafetyCarsValue {
    Random,
    Actual,
    Off,
}

impl From<SafetyCarsValue> for f1_cli_engine::model::SafetyCars {
    fn from(v: SafetyCarsValue) -> Self {
        match v {
            SafetyCarsValue::Random => Self::Random,
            SafetyCarsValue::Actual => Self::Actual,
            SafetyCarsValue::Off => Self::Off,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum CacheCmd {
    /// Entries, size and age per provider.
    Status,
    /// Fetch a whole season into the cache for offline use. Re-run to resume.
    Download {
        #[command(flatten)]
        season: SeasonArg,
    },
    /// Delete cached data.
    Clear {
        /// Only this provider (e.g. jolpica).
        #[arg(long)]
        provider: Option<String>,
    },
}
