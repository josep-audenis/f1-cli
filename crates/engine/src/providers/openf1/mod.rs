//! OpenF1 (<https://openf1.org>): session-level timing data, 2023 onwards: sprint
//! qualifying classifications, laps with sectors, car telemetry, stints, weather, race
//! control, intervals and overtakes.
//! Data licence: CC BY-NC-SA 4.0, non-commercial use. Historical data needs no auth.

use std::time::Duration;

use jiff::Timestamp;
use serde::Deserialize;

use crate::fetch::{Fetcher, SourceInfo};
use crate::model::{RaceControlMessage, WeatherSample};
use crate::{Error, Result};

pub const PROVIDER: &str = "openf1";
pub const LICENSE: &str = "CC BY-NC-SA 4.0";
pub const DEFAULT_BASE_URL: &str = "https://api.openf1.org/v1/";
/// Free tier: 3 req/s and 30 req/min. 2 req/s keeps bursts safe; a command makes at most
/// a handful of OpenF1 requests (one per endpoint, laps one per driver).
pub const MIN_INTERVAL: Duration = Duration::from_millis(500);
/// First season OpenF1 covers.
pub const FIRST_SEASON: u16 = 2023;

pub(crate) struct OpenF1 {
    pub(crate) f: Fetcher,
}

#[derive(Debug, Deserialize)]
struct SessionDto {
    session_key: u32,
    session_name: String,
    date_start: Timestamp,
    #[serde(default)]
    is_cancelled: bool,
}

#[derive(Debug, Deserialize)]
struct ResultDto {
    position: Option<u32>,
    driver_number: u32,
    /// Qualifying sessions: one entry per segment, in seconds (null = no time set).
    #[serde(default)]
    duration: serde_json::Value,
}

pub struct Session {
    pub key: u32,
    /// e.g. "Practice 1", "Sprint Qualifying", "Race" (same as `SessionKind::label`).
    pub name: String,
    pub start: Timestamp,
}

#[derive(Debug, Deserialize)]
struct LapDto {
    driver_number: u32,
    lap_number: u32,
    date_start: Option<Timestamp>,
    duration_sector_1: Option<f64>,
    duration_sector_2: Option<f64>,
    duration_sector_3: Option<f64>,
    lap_duration: Option<f64>,
    st_speed: Option<u32>,
    #[serde(default)]
    is_pit_out_lap: bool,
}

/// One lap of one driver.
pub struct LapRow {
    pub lap: u32,
    pub start: Option<Timestamp>,
    pub time_ms: Option<u64>,
    pub sectors_ms: [Option<u64>; 3],
    pub speed_trap_kph: Option<u32>,
    pub pit_out: bool,
}

#[derive(Debug, Deserialize)]
struct CarDto {
    date: Timestamp,
    speed: Option<f64>,
    rpm: Option<u32>,
    n_gear: Option<u32>,
    throttle: Option<f64>,
    brake: Option<f64>,
    drs: Option<u32>,
}

/// One car_data sample (about 3.7 Hz).
pub struct CarSample {
    pub time: Timestamp,
    pub speed_kph: Option<f64>,
    pub rpm: Option<u32>,
    pub gear: Option<u32>,
    pub throttle_pct: Option<f64>,
    pub brake: Option<bool>,
    /// Raw DRS code: 10, 12 and 14 mean open.
    pub drs: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct StintRow {
    pub driver_number: u32,
    pub stint_number: u32,
    pub lap_start: Option<u32>,
    pub lap_end: Option<u32>,
    pub compound: Option<String>,
    pub tyre_age_at_start: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct WeatherDto {
    date: Timestamp,
    air_temperature: Option<f64>,
    track_temperature: Option<f64>,
    humidity: Option<f64>,
    pressure: Option<f64>,
    rainfall: Option<f64>,
    wind_speed: Option<f64>,
    wind_direction: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RaceControlDto {
    date: Timestamp,
    lap_number: Option<u32>,
    category: String,
    flag: Option<String>,
    scope: Option<String>,
    sector: Option<u32>,
    driver_number: Option<u32>,
    message: String,
}

#[derive(Debug, Deserialize)]
struct LocationDto {
    date: Timestamp,
    x: f64,
    y: f64,
}

#[derive(Debug, Deserialize)]
struct IntervalDto {
    date: Timestamp,
    /// Seconds, or a string such as "+1 LAP" for a lapped car.
    gap_to_leader: serde_json::Value,
    interval: serde_json::Value,
}

/// A gap as OpenF1 publishes it: seconds, or whole laps for a lapped car.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gap {
    Ms(u64),
    Laps(u32),
}

impl Gap {
    /// Numbers are seconds; "+N LAP(S)" is laps. Anything else (null included) is unknown.
    fn parse(v: &serde_json::Value) -> Option<Gap> {
        if let Some(s) = v.as_f64() {
            return (s.is_finite() && s >= 0.0).then(|| Gap::Ms((s * 1000.0).round() as u64));
        }
        let n = v
            .as_str()?
            .trim()
            .strip_prefix('+')?
            .split_whitespace()
            .next()?;
        n.parse().ok().map(Gap::Laps)
    }
}

/// One intervals sample of one car (about every 4 s, races only).
pub struct IntervalRow {
    pub time: Timestamp,
    pub gap_to_leader: Option<Gap>,
    pub interval: Option<Gap>,
}

#[derive(Debug, Deserialize)]
pub struct PositionRow {
    pub date: Timestamp,
    pub driver_number: u32,
    pub position: u32,
}

#[derive(Debug, Deserialize)]
pub struct OvertakeRow {
    pub date: Timestamp,
    pub position: u32,
    pub overtaking_driver_number: u32,
    pub overtaken_driver_number: u32,
}

/// One row of a qualifying-type session classification.
pub struct QualifyingRow {
    pub position: Option<u32>,
    pub driver_number: u32,
    pub segments_ms: [Option<u64>; 3],
}

type Sources = Vec<SourceInfo>;

fn parse<T: serde::de::DeserializeOwned>(what: &str, body: serde_json::Value) -> Result<T> {
    serde_json::from_value(body)
        .map_err(|e| Error::provider(PROVIDER, format!("unexpected {what} response: {e}")))
}

/// Sorted by car, then lap.
fn lap_rows(rows: Vec<LapDto>) -> Result<Vec<(u32, LapRow)>> {
    let ms =
        |v: Option<f64>| seconds_to_ms(&v.map_or(serde_json::Value::Null, serde_json::Value::from));
    let mut out = rows
        .into_iter()
        .map(|r| {
            Ok((
                r.driver_number,
                LapRow {
                    lap: r.lap_number,
                    start: r.date_start,
                    time_ms: ms(r.lap_duration)?,
                    sectors_ms: [
                        ms(r.duration_sector_1)?,
                        ms(r.duration_sector_2)?,
                        ms(r.duration_sector_3)?,
                    ],
                    speed_trap_kph: r.st_speed,
                    pit_out: r.is_pit_out_lap,
                },
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    out.sort_by_key(|(n, l)| (*n, l.lap));
    Ok(out)
}

fn seconds_to_ms(v: &serde_json::Value) -> Result<Option<u64>> {
    match v {
        serde_json::Value::Null => Ok(None),
        v => match v.as_f64() {
            Some(s) if s.is_finite() && s >= 0.0 => Ok(Some((s * 1000.0).round() as u64)),
            _ => Err(Error::provider(
                PROVIDER,
                format!("unexpected duration value {v}"),
            )),
        },
    }
}

impl OpenF1 {
    /// Non-cancelled sessions of `year` (2023 "Sprint Shootout" is named "Sprint Qualifying").
    pub fn sessions(&self, year: u16, s: &mut Sources) -> Result<Vec<Session>> {
        let key = format!("sessions?year={year}");
        let rows: Vec<SessionDto> = parse("sessions", self.f.get(&key, Some(year), s)?)?;
        Ok(rows
            .into_iter()
            .filter(|r| !r.is_cancelled)
            .map(|r| Session {
                key: r.session_key,
                name: r.session_name,
                start: r.date_start,
            })
            .collect())
    }

    pub fn laps(
        &self,
        session_key: u32,
        driver_number: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<LapRow>> {
        let key = format!("laps?driver_number={driver_number}&session_key={session_key}");
        Ok(lap_rows(parse("laps", self.f.get(&key, Some(year), s)?)?)?
            .into_iter()
            .map(|x| x.1)
            .collect())
    }

    /// Laps of every car in a session (one request), as (car number, lap).
    pub fn session_laps(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<(u32, LapRow)>> {
        let key = format!("laps?session_key={session_key}");
        lap_rows(parse("laps", self.f.get(&key, Some(year), s)?)?)
    }

    /// Running-order changes of a session, oldest first.
    pub fn positions(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<PositionRow>> {
        let key = format!("position?session_key={session_key}");
        let mut rows: Vec<PositionRow> = parse("position", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows)
    }

    /// Car channels of one car between two instants (one request per lap).
    pub fn car_data(
        &self,
        session_key: u32,
        driver_number: u32,
        (from, to): (Timestamp, Timestamp),
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<CarSample>> {
        let t = |x: Timestamp| x.strftime("%Y-%m-%dT%H:%M:%S%.3f").to_string();
        let key = format!(
            "car_data?date%3C={}&date%3E={}&driver_number={driver_number}&session_key={session_key}",
            t(to),
            t(from)
        );
        let mut rows: Vec<CarDto> = parse("car_data", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows
            .into_iter()
            .map(|r| CarSample {
                time: r.date,
                speed_kph: r.speed,
                rpm: r.rpm,
                gear: r.n_gear,
                throttle_pct: r.throttle,
                brake: r.brake.map(|b| b > 0.0),
                drs: r.drs,
            })
            .collect())
    }

    /// Car positions (x, y, in OpenF1's track units) between `from` and `to`, oldest first.
    /// The request window is widened to whole seconds, then trimmed.
    pub fn location(
        &self,
        session_key: u32,
        driver_number: u32,
        (from, to): (Timestamp, Timestamp),
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<(Timestamp, f64, f64)>> {
        let sec =
            |x: i64| Timestamp::from_second(x).map(|t| t.strftime("%Y-%m-%dT%H:%M:%S").to_string());
        let (a, b) = (
            sec(from.as_second()).map_err(|e| Error::provider(PROVIDER, e.to_string()))?,
            sec(to.as_second() + 1).map_err(|e| Error::provider(PROVIDER, e.to_string()))?,
        );
        let key = format!(
            "location?date%3C={b}&date%3E={a}&driver_number={driver_number}&session_key={session_key}"
        );
        let mut rows: Vec<LocationDto> = parse("location", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows
            .into_iter()
            .filter(|r| from <= r.date && r.date <= to)
            .map(|r| (r.date, r.x, r.y))
            .collect())
    }

    pub fn stints(&self, session_key: u32, year: u16, s: &mut Sources) -> Result<Vec<StintRow>> {
        let key = format!("stints?session_key={session_key}");
        let mut rows: Vec<StintRow> = parse("stints", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| (r.driver_number, r.stint_number));
        Ok(rows)
    }

    pub fn weather(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<WeatherSample>> {
        let key = format!("weather?session_key={session_key}");
        let mut rows: Vec<WeatherDto> = parse("weather", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows
            .into_iter()
            .map(|r| WeatherSample {
                time: r.date,
                air_c: r.air_temperature,
                track_c: r.track_temperature,
                humidity_pct: r.humidity,
                pressure_hpa: r.pressure,
                rainfall: r.rainfall.map(|x| x > 0.0),
                wind_speed_ms: r.wind_speed,
                wind_direction_deg: r.wind_direction,
            })
            .collect())
    }

    pub fn race_control(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<RaceControlMessage>> {
        let key = format!("race_control?session_key={session_key}");
        let mut rows: Vec<RaceControlDto> =
            parse("race_control", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows
            .into_iter()
            .map(|r| RaceControlMessage {
                time: r.date,
                lap: r.lap_number,
                category: r.category,
                flag: r.flag,
                scope: r.scope,
                sector: r.sector,
                car_number: r.driver_number,
                message: r.message,
            })
            .collect())
    }

    pub fn intervals(
        &self,
        session_key: u32,
        driver_number: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<IntervalRow>> {
        let key = format!("intervals?driver_number={driver_number}&session_key={session_key}");
        let mut rows: Vec<IntervalDto> = parse("intervals", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows
            .into_iter()
            .map(|r| IntervalRow {
                time: r.date,
                gap_to_leader: Gap::parse(&r.gap_to_leader),
                interval: Gap::parse(&r.interval),
            })
            .collect())
    }

    pub fn overtakes(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<OvertakeRow>> {
        let key = format!("overtakes?session_key={session_key}");
        let mut rows: Vec<OvertakeRow> = parse("overtakes", self.f.get(&key, Some(year), s)?)?;
        rows.sort_by_key(|r| r.date);
        Ok(rows)
    }

    pub fn qualifying_classification(
        &self,
        session_key: u32,
        year: u16,
        s: &mut Sources,
    ) -> Result<Vec<QualifyingRow>> {
        let key = format!("session_result?session_key={session_key}");
        let rows: Vec<ResultDto> = parse("session_result", self.f.get(&key, Some(year), s)?)?;
        rows.into_iter()
            .map(|r| {
                let seg = |i: usize| match r.duration.as_array() {
                    Some(a) => a.get(i).map_or(Ok(None), seconds_to_ms),
                    None => Ok(None),
                };
                Ok(QualifyingRow {
                    position: r.position,
                    driver_number: r.driver_number,
                    segments_ms: [seg(0)?, seg(1)?, seg(2)?],
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps() {
        use serde_json::json;
        assert_eq!(Gap::parse(&json!(1.2345)), Some(Gap::Ms(1235)));
        assert_eq!(Gap::parse(&json!(0.0)), Some(Gap::Ms(0)));
        assert_eq!(Gap::parse(&json!("+1 LAP")), Some(Gap::Laps(1)));
        assert_eq!(Gap::parse(&json!("+3 LAPS")), Some(Gap::Laps(3)));
        assert_eq!(Gap::parse(&json!(null)), None);
        assert_eq!(Gap::parse(&json!("n/a")), None);
    }

    #[test]
    fn durations() {
        assert_eq!(
            seconds_to_ms(&serde_json::json!(91.212)).unwrap(),
            Some(91_212)
        );
        assert_eq!(seconds_to_ms(&serde_json::Value::Null).unwrap(), None);
        assert!(seconds_to_ms(&serde_json::json!("x")).is_err());
        assert!(seconds_to_ms(&serde_json::json!(-1.0)).is_err());
    }
}
