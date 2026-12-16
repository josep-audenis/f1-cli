//! Provider-independent domain types. Everything a consumer (CLI, MCP, SDK) sees.
//!
//! Conventions: durations are integer milliseconds (`*_ms`), timestamps are UTC,
//! absent data is `None` (never `0` or `""`).

use jiff::{Timestamp, civil::Date};
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Circuit {
    /// Canonical circuit id, e.g. "monza".
    pub id: String,
    pub name: String,
    pub locality: String,
    pub country: String,
    pub lat: Option<f64>,
    pub long: Option<f64>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    Fp1,
    Fp2,
    Fp3,
    SprintQualifying,
    Sprint,
    Qualifying,
    Race,
}

impl SessionKind {
    pub fn label(self) -> &'static str {
        match self {
            SessionKind::Fp1 => "Practice 1",
            SessionKind::Fp2 => "Practice 2",
            SessionKind::Fp3 => "Practice 3",
            SessionKind::SprintQualifying => "Sprint Qualifying",
            SessionKind::Sprint => "Sprint",
            SessionKind::Qualifying => "Qualifying",
            SessionKind::Race => "Race",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Session {
    pub kind: SessionKind,
    #[schemars(with = "String")]
    pub date: Date,
    /// Start time in UTC. `None` when the provider has only a date (common before ~2005).
    #[schemars(with = "Option<String>")]
    pub start: Option<Timestamp>,
}

/// A race weekend ("meeting"). Identified by `(season, round)`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Event {
    pub season: u16,
    pub round: u8,
    pub name: String,
    pub circuit: Circuit,
    /// Race date.
    #[schemars(with = "String")]
    pub date: Date,
    /// Race start in UTC, if known.
    #[schemars(with = "Option<String>")]
    pub start: Option<Timestamp>,
    pub sprint_weekend: bool,
    /// All sessions with a published time, chronological, including the race.
    pub sessions: Vec<Session>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Calendar {
    pub season: u16,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Driver {
    /// Canonical driver id, e.g. "norris". Stable across seasons.
    pub id: String,
    /// Three-letter code, e.g. "NOR". Missing for many pre-2000s drivers.
    pub code: Option<String>,
    /// Current permanent number as published by the provider (not necessarily the
    /// number raced in a given season).
    pub permanent_number: Option<u32>,
    pub given_name: String,
    pub family_name: String,
    #[schemars(with = "Option<String>")]
    pub date_of_birth: Option<Date>,
    pub nationality: Option<String>,
    pub url: Option<String>,
}

impl Driver {
    pub fn full_name(&self) -> String {
        format!("{} {}", self.given_name, self.family_name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Team {
    /// Canonical constructor id, e.g. "ferrari".
    pub id: String,
    pub name: String,
    pub nationality: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverStanding {
    /// `None` when the driver is unclassified (e.g. excluded from the championship).
    pub position: Option<u32>,
    pub position_text: String,
    pub points: f64,
    pub wins: u32,
    pub driver: Driver,
    /// Teams driven for in the season, in provider order.
    pub teams: Vec<Team>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverStandings {
    pub season: u16,
    /// Standings are as of the end of this round.
    pub round: u8,
    pub entries: Vec<DriverStanding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ConstructorStanding {
    pub position: Option<u32>,
    pub position_text: String,
    pub points: f64,
    pub wins: u32,
    pub team: Team,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ConstructorStandings {
    pub season: u16,
    pub round: u8,
    pub entries: Vec<ConstructorStanding>,
}

/// Short reference to an event, embedded in results.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EventRef {
    pub season: u16,
    pub round: u8,
    pub name: String,
    pub circuit_id: String,
    #[schemars(with = "String")]
    pub date: Date,
}

impl Event {
    pub fn to_ref(&self) -> EventRef {
        EventRef {
            season: self.season,
            round: self.round,
            name: self.name.clone(),
            circuit_id: self.circuit.id.clone(),
            date: self.date,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RaceKind {
    Race,
    Sprint,
}

/// Classification outcome, derived from the provider's position text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Classified,
    Retired,
    Disqualified,
    Excluded,
    /// Withdrawn / did not start.
    Withdrawn,
    FailedToQualify,
    NotClassified,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FastestLap {
    /// Rank of this lap among all drivers' fastest laps (1 = fastest of the race).
    pub rank: Option<u32>,
    pub lap: Option<u32>,
    pub time_ms: Option<u64>,
    pub avg_speed_kph: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RaceResult {
    /// Finishing order as published (also set for non-classified cars).
    pub position: u32,
    /// "1".."20" when classified, otherwise a letter (R, D, E, W, F, N).
    pub position_text: String,
    pub outcome: Outcome,
    /// Car number raced at this event.
    pub number: Option<u32>,
    pub driver: Driver,
    pub team: Team,
    /// Starting grid slot. 0 means a pit-lane start.
    pub grid: Option<u32>,
    pub laps: Option<u32>,
    /// Provider status text, e.g. "Finished", "+1 Lap", "Retired".
    pub status: String,
    pub points: f64,
    /// Total race time; only published for cars on the lead lap.
    pub time_ms: Option<u64>,
    /// Provider display time: winner's total time, or the gap ("+5.123") for others.
    pub time_text: Option<String>,
    pub fastest_lap: Option<FastestLap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RaceResults {
    pub event: EventRef,
    pub kind: RaceKind,
    pub entries: Vec<RaceResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct QualifyingResult {
    /// `None` when the provider gives no classified position (e.g. did not start).
    pub position: Option<u32>,
    pub number: Option<u32>,
    pub driver: Driver,
    pub team: Team,
    /// Best time per segment: Q1/Q2/Q3, or SQ1/SQ2/SQ3 for sprint qualifying.
    pub q1_ms: Option<u64>,
    pub q2_ms: Option<u64>,
    pub q3_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct QualifyingResults {
    pub event: EventRef,
    /// `qualifying` or `sprint_qualifying`.
    pub session: SessionKind,
    pub entries: Vec<QualifyingResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverProfile {
    pub driver: Driver,
    pub season: u16,
    /// Championship position in `season`; `None` if not classified or no standings yet.
    pub position: Option<u32>,
    pub points: Option<f64>,
    pub wins: Option<u32>,
    pub teams: Vec<Team>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TeamProfile {
    pub team: Team,
    pub season: u16,
    pub position: Option<u32>,
    pub points: Option<f64>,
    pub wins: Option<u32>,
    /// Drivers entered by the team in `season`, as published by the provider
    /// (includes reserve drivers who only took part in practice).
    pub drivers: Vec<Driver>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CircuitWinner {
    pub event: EventRef,
    pub driver: Driver,
    pub team: Team,
    /// Grid slot the winner started from (0 = pit lane).
    pub grid: Option<u32>,
    /// Driver who started from grid position 1. Usually the pole sitter, unless a
    /// penalty changed the grid.
    pub pole_start: Option<Driver>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CircuitProfile {
    pub circuit: Circuit,
    /// Race winners at this circuit, most recent first.
    pub winners: Vec<CircuitWinner>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Lap {
    pub lap: u32,
    /// When the lap started (OpenF1, 2023 onwards).
    #[schemars(with = "Option<String>")]
    pub start: Option<Timestamp>,
    /// Running position at the end of the lap (races only).
    pub position: Option<u32>,
    pub time_ms: Option<u64>,
    /// Sector times, speed trap, pit-out flag and tyre: from OpenF1, 2023 onwards.
    pub sector1_ms: Option<u64>,
    pub sector2_ms: Option<u64>,
    pub sector3_ms: Option<u64>,
    pub speed_trap_kph: Option<u32>,
    pub pit_out_lap: Option<bool>,
    pub stint: Option<u32>,
    /// e.g. "SOFT", "MEDIUM", "HARD", "INTERMEDIATE", "WET".
    pub compound: Option<String>,
    /// Laps on this set of tyres when the lap started (0 = new set).
    pub tyre_age: Option<u32>,
}

impl Lap {
    pub fn basic(lap: u32, position: Option<u32>, time_ms: Option<u64>) -> Self {
        Lap {
            lap,
            start: None,
            position,
            time_ms,
            sector1_ms: None,
            sector2_ms: None,
            sector3_ms: None,
            speed_trap_kph: None,
            pit_out_lap: None,
            stint: None,
            compound: None,
            tyre_age: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverLaps {
    pub event: EventRef,
    pub session: SessionKind,
    pub driver: Driver,
    pub laps: Vec<Lap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TelemetrySample {
    #[schemars(with = "String")]
    pub time: Timestamp,
    /// Since the start of the lap.
    pub elapsed_ms: u64,
    /// Integrated from speed since the start of the lap (see `method`).
    pub distance_m: f64,
    pub speed_kph: Option<f64>,
    pub rpm: Option<u32>,
    pub gear: Option<u32>,
    pub throttle_pct: Option<f64>,
    pub brake: Option<bool>,
    pub drs_open: Option<bool>,
    /// With `--vs`: the compared lap's time at this distance minus this lap's. Positive
    /// means the compared driver is behind here. `None` past the compared lap's distance.
    pub delta_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LapTrace {
    pub driver: Driver,
    pub lap: u32,
    pub lap_time_ms: Option<u64>,
    pub compound: Option<String>,
    pub samples: Vec<TelemetrySample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LapTelemetry {
    pub event: EventRef,
    pub session: SessionKind,
    pub lap: LapTrace,
    /// The lap compared against (`--vs`); its samples carry no `delta_ms`.
    pub vs: Option<LapTrace>,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Stint {
    pub number: u32,
    /// Car number in the session.
    pub car_number: u32,
    /// `None` for a car that has no classified entry this weekend (e.g. a practice-only driver).
    pub driver: Option<Driver>,
    pub compound: Option<String>,
    pub lap_start: Option<u32>,
    pub lap_end: Option<u32>,
    pub tyre_age_at_start: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Stints {
    pub event: EventRef,
    pub session: SessionKind,
    /// By car number, then stint.
    pub entries: Vec<Stint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WeatherSample {
    #[schemars(with = "String")]
    pub time: Timestamp,
    pub air_c: Option<f64>,
    pub track_c: Option<f64>,
    pub humidity_pct: Option<f64>,
    pub pressure_hpa: Option<f64>,
    pub rainfall: Option<bool>,
    pub wind_speed_ms: Option<f64>,
    pub wind_direction_deg: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Weather {
    pub event: EventRef,
    pub session: SessionKind,
    /// About one sample per minute, oldest first.
    pub samples: Vec<WeatherSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RaceControlMessage {
    #[schemars(with = "String")]
    pub time: Timestamp,
    pub lap: Option<u32>,
    /// e.g. "Flag", "SafetyCar", "Drs", "CarEvent", "SessionStatus", "Other".
    pub category: String,
    pub flag: Option<String>,
    pub scope: Option<String>,
    pub sector: Option<u32>,
    pub car_number: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RaceControl {
    pub event: EventRef,
    pub session: SessionKind,
    pub messages: Vec<RaceControlMessage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StintPace {
    pub stint: u32,
    pub compound: Option<String>,
    /// Clean laps used.
    pub laps: u32,
    pub median_ms: u64,
    /// Lap-time change per lap of tyre age (ordinary least squares). Not fuel-corrected:
    /// fuel burn makes laps faster, so true tyre degradation is larger than this.
    /// `None` with fewer than 3 clean laps.
    pub slope_ms_per_lap: Option<f64>,
    /// Standard error of the slope.
    pub slope_stderr_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverPace {
    pub driver: Driver,
    pub laps_total: u32,
    pub laps_clean: u32,
    pub best_ms: Option<u64>,
    pub median_ms: Option<u64>,
    pub mean_ms: Option<u64>,
    /// Sample standard deviation of clean laps.
    pub stdev_ms: Option<f64>,
    pub stints: Vec<StintPace>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Pace {
    pub event: EventRef,
    pub session: SessionKind,
    pub drivers: Vec<DriverPace>,
    /// Median clean-lap time of the first driver minus the second (two drivers only).
    pub median_delta_ms: Option<i64>,
    /// How laps were filtered and what the numbers do not account for.
    pub method: Vec<String>,
}

/// `f1 simulate`: a lap-time model fitted to one race, and strategies run through it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Simulation {
    pub event: EventRef,
    pub session: SessionKind,
    pub driver: Driver,
    /// Race distance in laps.
    pub laps: u32,
    pub model: SimModel,
    /// The driver's actual strategy first, then the proposed one.
    pub strategies: Vec<SimStrategy>,
    /// Proposed minus actual, per run: negative means the proposed strategy is faster.
    pub delta: SimSpread<i64>,
    /// Share of runs in which the proposed strategy is faster (0 to 1).
    pub proposed_faster_share: f64,
    /// The driver's real time from lap 2 to the finish, when they finished every lap.
    pub actual_ms: Option<u64>,
    pub runs: u32,
    pub seed: u64,
    pub method: Vec<String>,
    /// Warnings about this strategy or this race (e.g. one dry compound only).
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SimModel {
    /// Clean laps the model was fitted on, all drivers.
    pub laps_used: u32,
    /// Lap-to-lap scatter the model does not explain.
    pub residual_sd_ms: f64,
    /// Lap-time change per lap of race progress (fuel burn; negative is faster).
    pub fuel_ms_per_lap: f64,
    pub fuel_stderr_ms: f64,
    /// Time lost by one stop against staying out (median over the race's green-flag stops).
    pub pit_loss_ms: f64,
    /// Spread of pit loss (interquartile range / 1.349).
    pub pit_loss_sd_ms: f64,
    pub pit_stops_used: u32,
    /// Compound offsets are against this compound.
    pub reference_compound: String,
    pub compounds: Vec<SimCompound>,
    /// Safety cars in the runs; `null` with `--safety-cars off`.
    pub safety_cars: Option<SimSafetyCars>,
}

/// Which safety cars `simulate` and `optimize` run with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SafetyCars {
    /// Drawn in every run at rates fitted on past races.
    Random,
    /// The race's own neutralisations, the same in every run.
    Actual,
    /// Every lap under green.
    Off,
}

/// Safety cars (SC) and virtual safety cars (VSC) in the runs: random, at rates that are
/// the same for every circuit, or the race's own.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SimSafetyCars {
    /// `random` or `actual` (see `--safety-cars`).
    pub mode: SafetyCars,
    /// Pit loss under an SC / VSC, as a share of the green-flag loss.
    pub sc_pit_loss_share: f64,
    pub vsc_pit_loss_share: f64,
    /// Random mode: chance of an SC from lap 1. `null` in actual mode, as are the rates
    /// and chances below.
    pub sc_start_chance: Option<f64>,
    /// Random mode: chance per green lap, from lap 2, that an SC / VSC starts.
    pub sc_per_lap: Option<f64>,
    pub vsc_per_lap: Option<f64>,
    /// Random mode: chance of at least one SC in a race of this length.
    pub race_sc_chance: Option<f64>,
    /// Random mode: chance of at least one SC or VSC in a race of this length.
    pub race_sc_or_vsc_chance: Option<f64>,
    /// Random mode: a strategy pits at the start of an SC / VSC when its next stop was
    /// due within this many laps.
    pub sc_react_laps: Option<u32>,
    pub vsc_react_laps: Option<u32>,
    /// Actual mode: the race's neutralisations, as replayed. Empty in random mode.
    pub actual: Vec<SimNeutralisation>,
}

/// Laps (inclusive) the race ran under an SC or VSC. Red flags count as an SC.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SimNeutralisation {
    /// `sc` or `vsc`.
    pub kind: String,
    pub from_lap: u32,
    pub to_lap: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SimCompound {
    pub compound: String,
    /// Clean laps on this compound, all drivers.
    pub laps: u32,
    /// Lap-time difference against the reference compound on new tyres.
    pub offset_ms: f64,
    pub offset_stderr_ms: f64,
    /// Lap-time change per lap of tyre age, fuel-corrected.
    pub wear_ms_per_lap: f64,
    pub wear_stderr_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SimStrategy {
    /// "actual" or "proposed".
    pub name: String,
    /// Stops at the end of these laps.
    pub pit_laps: Vec<u32>,
    /// Compound of each stint.
    pub compounds: Vec<String>,
    /// Simulated time from lap 2 to the finish, including pit losses.
    pub time: SimSpread<u64>,
}

/// `f1 optimize strategy`: the fastest strategies the race's model finds for one driver.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StrategyOptimization {
    pub event: EventRef,
    pub session: SessionKind,
    pub driver: Driver,
    /// Race distance in laps.
    pub laps: u32,
    pub model: SimModel,
    /// The driver's actual strategy, simulated alongside the candidates.
    pub actual: SimStrategy,
    /// Best first, by the median of candidate minus actual.
    pub candidates: Vec<StrategyCandidate>,
    /// Strategies screened by the model's expected time before the best were simulated.
    pub screened: u32,
    pub runs: u32,
    pub seed: u64,
    pub method: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StrategyCandidate {
    /// Stops at the end of these laps.
    pub pit_laps: Vec<u32>,
    /// Compound of each stint.
    pub compounds: Vec<String>,
    /// Simulated time from lap 2 to the finish, including pit losses.
    pub time: SimSpread<u64>,
    /// Candidate minus actual, per run: negative means the candidate is faster.
    pub delta: SimSpread<i64>,
    /// Share of runs in which the candidate is faster than the actual strategy (0 to 1).
    pub faster_share: f64,
}

/// `f1 backtest`: the model fitted on the start of a race, checked on the rest.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Backtest {
    pub event: EventRef,
    pub session: SessionKind,
    /// Race distance in laps.
    pub laps: u32,
    /// The model is fitted on laps 1 to this.
    pub fit_laps: u32,
    /// Green-flag laps after `fit_laps`, predicted and compared.
    pub laps_predicted: u32,
    pub summary: BacktestSummary,
    pub drivers: Vec<BacktestDriver>,
    /// Drivers left out, with the reason.
    pub skipped: Vec<String>,
    pub runs: u32,
    pub seed: u64,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BacktestSummary {
    pub drivers: u32,
    /// Share of drivers whose real time fell within P10 to P90 (about 0.8 if calibrated).
    pub within_p10_p90_share: f64,
    pub median_abs_error_ms: u64,
    /// Mean of real minus predicted P50: positive means the model is too optimistic.
    pub mean_error_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BacktestDriver {
    pub driver: Option<Driver>,
    pub car_number: u32,
    /// Stops in the predicted laps.
    pub stops_predicted: u32,
    /// Real time over the predicted laps.
    pub actual_ms: u64,
    pub predicted: SimSpread<u64>,
    /// Real minus predicted P50.
    pub error_ms: i64,
    pub within_p10_p90: bool,
}

/// 10th, 50th and 90th percentiles over the runs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct SimSpread<T> {
    pub p10: T,
    pub p50: T,
    pub p90: T,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct SectorTime {
    pub ms: u64,
    /// Lap the time was set on.
    pub lap: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverSectors {
    pub driver: Driver,
    pub laps: u32,
    pub best_lap_ms: Option<u64>,
    pub best_lap: Option<u32>,
    pub sector1: Option<SectorTime>,
    pub sector2: Option<SectorTime>,
    pub sector3: Option<SectorTime>,
    /// Sum of the three best sectors; `None` if one is missing.
    pub ideal_lap_ms: Option<u64>,
    /// Highest speed-trap reading of the session.
    pub top_speed_trap_kph: Option<u32>,
}

/// First driver minus second.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SectorDelta {
    pub sector1_ms: Option<i64>,
    pub sector2_ms: Option<i64>,
    pub sector3_ms: Option<i64>,
    pub ideal_lap_ms: Option<i64>,
    pub best_lap_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Sectors {
    pub event: EventRef,
    pub session: SessionKind,
    pub drivers: Vec<DriverSectors>,
    /// Two drivers only.
    pub delta: Option<SectorDelta>,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReplayCar {
    /// Running position (OpenF1 position data at the frame time).
    pub position: Option<u32>,
    pub car_number: u32,
    /// `None` for a car without a classified entry this weekend.
    pub driver: Option<Driver>,
    pub laps_completed: u32,
    /// At the car's latest timing-line crossing. 0 for the leader.
    pub gap_to_leader_ms: Option<u64>,
    /// Laps behind the leader, for a lapped car.
    pub laps_down: Option<u32>,
    /// Gap to the car ahead in running order, from both cars' latest crossings.
    pub interval_ms: Option<u64>,
    pub last_lap_ms: Option<u64>,
    pub best_lap_ms: Option<u64>,
    /// Tyre on the lap in progress.
    pub compound: Option<String>,
    pub tyre_age: Option<u32>,
    pub pit_stops: u32,
}

/// The state of a session at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReplayFrame {
    pub event: EventRef,
    pub session: SessionKind,
    #[schemars(with = "String")]
    pub time: Timestamp,
    /// The leader's lap in progress (the last lap once the leader has finished).
    pub lap: u32,
    pub total_laps: u32,
    /// In running order.
    pub cars: Vec<ReplayCar>,
    /// The latest race control messages, oldest first.
    pub race_control: Vec<RaceControlMessage>,
    pub weather: Option<WeatherSample>,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct GapLap {
    pub lap: u32,
    /// Race position at the end of the lap (races only, from Jolpica).
    pub position: Option<u32>,
    /// 0 for the leader. `None` when lapped (see `laps_down`) or unknown.
    pub gap_to_leader_ms: Option<u64>,
    /// Laps behind the leader, for a lapped car.
    pub laps_down: Option<u32>,
    /// Gap to the car ahead. `None` when lapped by it or unknown.
    pub interval_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverGaps {
    pub driver: Driver,
    pub laps: Vec<GapLap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Gaps {
    pub event: EventRef,
    pub session: SessionKind,
    pub drivers: Vec<DriverGaps>,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Overtake {
    #[schemars(with = "String")]
    pub time: Timestamp,
    /// Position the overtaking car gained.
    pub position: u32,
    pub overtaking_car: u32,
    /// `None` for a car without a classified entry this weekend.
    pub overtaking: Option<Driver>,
    pub overtaken_car: u32,
    pub overtaken: Option<Driver>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OvertakeTally {
    pub car_number: u32,
    pub driver: Option<Driver>,
    pub made: u32,
    pub lost: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Overtakes {
    pub event: EventRef,
    pub session: SessionKind,
    /// Oldest first.
    pub overtakes: Vec<Overtake>,
    /// Most overtakes made first.
    pub by_driver: Vec<OvertakeTally>,
    pub method: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PitStop {
    pub driver: Driver,
    /// 1 for the driver's first stop.
    pub stop: u32,
    pub lap: u32,
    /// Time from pit-lane entry to exit, as published by the provider.
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PitStops {
    pub event: EventRef,
    /// In stop order (by lap).
    pub entries: Vec<PitStop>,
}

/// One season of a driver's or team's career, from the end-of-season standings.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SeasonRecord {
    pub season: u16,
    /// `None` when unclassified, or (teams) before the constructors' championship (1958).
    pub position: Option<u32>,
    pub points: Option<f64>,
    pub wins: Option<u32>,
    /// Driver careers: teams driven for. Empty for team careers.
    pub teams: Vec<Team>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CareerTotals {
    pub seasons: u32,
    /// Championships won. The season in progress does not count.
    pub titles: u32,
    /// Grands prix entered (sprints not included).
    pub entries: u32,
    pub wins: u32,
    /// Top-three finishes; for teams, every car on the podium counts.
    pub podiums: u32,
    /// Races started from grid position 1.
    pub pole_starts: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DriverCareer {
    pub driver: Driver,
    pub totals: CareerTotals,
    pub seasons: Vec<SeasonRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TeamCareer {
    pub team: Team,
    pub totals: CareerTotals,
    pub seasons: Vec<SeasonRecord>,
}

/// One driver's grand prix in a head-to-head.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct H2hEntry {
    pub qualifying: Option<u32>,
    pub grid: Option<u32>,
    pub position: u32,
    pub position_text: String,
    pub points: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct H2hRace {
    pub event: EventRef,
    /// `None` when the driver did not take part.
    pub a: Option<H2hEntry>,
    pub b: Option<H2hEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct H2hDriver {
    pub driver: Driver,
    /// Championship position and points (sprints included), from the standings.
    pub position: Option<u32>,
    pub points: Option<f64>,
    pub wins: u32,
    pub podiums: u32,
    /// Grands prix where both took part and this driver finished ahead.
    pub races_ahead: u32,
    /// Qualifying sessions where both are classified and this driver was ahead.
    pub qualifying_ahead: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Comparison {
    pub season: u16,
    pub a: H2hDriver,
    pub b: H2hDriver,
    pub races: Vec<H2hRace>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Wins,
    /// Races started from grid position 1.
    PoleStarts,
    Podiums,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RecordEntry {
    /// Tied counts share a rank (1, 2, 2, 4).
    pub rank: u32,
    /// Driver id or team id.
    pub id: String,
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Records {
    pub kind: RecordKind,
    /// `true` when counted per team instead of per driver.
    pub teams: bool,
    pub entries: Vec<RecordEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DownloadReport {
    pub season: u16,
    /// Completed rounds covered.
    pub rounds: u32,
    /// Provider responses the season needs (pages included).
    pub requests: u32,
    /// Of those, fetched from the network on this run (the rest were fresh in the cache).
    pub fetched: u32,
}
