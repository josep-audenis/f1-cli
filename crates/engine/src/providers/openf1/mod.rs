//! OpenF1 (<https://openf1.org>): session-level timing data, 2023 onwards. Used where
//! Jolpica has no data (currently: sprint qualifying classifications).
//! Data licence: CC BY-NC-SA 4.0, non-commercial use. Historical data needs no auth.

use std::time::Duration;

use jiff::Timestamp;
use serde::Deserialize;

use crate::fetch::{Fetcher, SourceInfo};
use crate::{Error, Result};

pub const PROVIDER: &str = "openf1";
pub const LICENSE: &str = "CC BY-NC-SA 4.0";
pub const DEFAULT_BASE_URL: &str = "https://api.openf1.org/v1/";
/// Free tier: 3 req/s and 30 req/min. 2 req/s keeps bursts safe; commands make ≤ 2 requests.
pub const MIN_INTERVAL: Duration = Duration::from_millis(500);
/// First season OpenF1 covers.
pub const FIRST_SEASON: u16 = 2023;

pub(crate) struct OpenF1 {
    pub(crate) f: Fetcher,
}

#[derive(Debug, Deserialize)]
struct SessionDto {
    session_key: u32,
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
    pub start: Timestamp,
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
    /// Non-cancelled sprint qualifying sessions of `year` (2023 "Sprint Shootout" included).
    pub fn sprint_qualifying_sessions(&self, year: u16, s: &mut Sources) -> Result<Vec<Session>> {
        let key = format!("sessions?session_name=Sprint%20Qualifying&year={year}");
        let rows: Vec<SessionDto> = parse("sessions", self.f.get(&key, Some(year), s)?)?;
        Ok(rows
            .into_iter()
            .filter(|r| !r.is_cancelled)
            .map(|r| Session {
                key: r.session_key,
                start: r.date_start,
            })
            .collect())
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
