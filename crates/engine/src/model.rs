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
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CircuitProfile {
    pub circuit: Circuit,
    /// Race winners at this circuit, most recent first.
    pub winners: Vec<CircuitWinner>,
}
