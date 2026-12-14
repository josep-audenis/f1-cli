//! Jolpica DTO → domain model. All string parsing lives here; a value that does not
//! parse is a provider error, never a silent default.

use std::str::FromStr;

use jiff::{Timestamp, civil::Date};

use super::dto;
use crate::model::*;
use crate::{Error, Result};

const P: &str = "jolpica";

fn bad(field: &str, value: &str) -> Error {
    Error::provider(P, format!("unexpected {field} value {value:?}"))
}

pub fn num<T: FromStr>(field: &str, s: &str) -> Result<T> {
    s.trim().parse().map_err(|_| bad(field, s))
}

pub fn opt_num<T: FromStr>(field: &str, s: Option<&String>) -> Result<Option<T>> {
    match s.map(|s| s.trim()) {
        None | Some("") => Ok(None),
        Some(v) => num(field, v).map(Some),
    }
}

fn date(field: &str, s: &str) -> Result<Date> {
    s.parse().map_err(|_| bad(field, s))
}

/// Jolpica splits timestamps into `date` ("2025-03-16") and `time` ("04:00:00Z").
fn timestamp(d: &str, t: Option<&String>) -> Result<Option<Timestamp>> {
    let Some(t) = t.map(|t| t.trim()).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let z = if t.ends_with('Z') { "" } else { "Z" };
    let s = format!("{d}T{t}{z}");
    s.parse().map(Some).map_err(|_| bad("time", &s))
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Parses "1:21.046", "21.046" or "1:31:44.742" into milliseconds.
pub fn lap_time_ms(s: &str) -> Option<u64> {
    let s = s.trim();
    let (whole, frac) = s.split_once('.').unwrap_or((s, "0"));
    if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut secs: u64 = 0;
    for part in whole.split(':') {
        if part.is_empty() {
            return None;
        }
        secs = secs.checked_mul(60)? + part.parse::<u64>().ok()?;
    }
    let millis: u64 = format!("{frac:0<3}").parse().ok()?;
    Some(secs * 1000 + millis)
}

fn opt_lap_time(field: &str, s: &Option<String>) -> Result<Option<u64>> {
    match non_empty(s) {
        None => Ok(None),
        Some(v) => lap_time_ms(&v).map(Some).ok_or_else(|| bad(field, &v)),
    }
}

pub fn circuit(c: &dto::Circuit) -> Result<Circuit> {
    Ok(Circuit {
        id: c.circuit_id.clone(),
        name: c.circuit_name.clone(),
        locality: c.location.locality.clone(),
        country: c.location.country.clone(),
        lat: opt_num("lat", c.location.lat.as_ref())?,
        long: opt_num("long", c.location.long.as_ref())?,
        url: non_empty(&c.url),
    })
}

pub fn driver(d: &dto::Driver) -> Result<Driver> {
    Ok(Driver {
        id: d.driver_id.clone(),
        code: non_empty(&d.code),
        permanent_number: opt_num("permanentNumber", d.permanent_number.as_ref())?,
        given_name: d.given_name.clone(),
        family_name: d.family_name.clone(),
        date_of_birth: match non_empty(&d.date_of_birth) {
            Some(s) => Some(date("dateOfBirth", &s)?),
            None => None,
        },
        nationality: non_empty(&d.nationality),
        url: non_empty(&d.url),
    })
}

pub fn team(c: &dto::Constructor) -> Team {
    Team {
        id: c.constructor_id.clone(),
        name: c.name.clone(),
        nationality: non_empty(&c.nationality),
        url: non_empty(&c.url),
    }
}

fn session(kind: SessionKind, dt: &dto::DateTime) -> Result<Session> {
    Ok(Session {
        kind,
        date: date("date", &dt.date)?,
        start: timestamp(&dt.date, dt.time.as_ref())?,
    })
}

pub fn event_ref(r: &dto::Race) -> Result<EventRef> {
    Ok(EventRef {
        season: num("season", &r.season)?,
        round: num("round", &r.round)?,
        name: r.race_name.clone(),
        circuit_id: r.circuit.circuit_id.clone(),
        date: date("date", &r.date)?,
    })
}

pub fn event(r: &dto::Race) -> Result<Event> {
    let start = timestamp(&r.date, r.time.as_ref())?;
    let date = date("date", &r.date)?;
    let mut sessions = Vec::new();
    for (kind, dt) in [
        (SessionKind::Fp1, &r.first_practice),
        (SessionKind::Fp2, &r.second_practice),
        (SessionKind::Fp3, &r.third_practice),
        (SessionKind::SprintQualifying, &r.sprint_qualifying),
        (SessionKind::Sprint, &r.sprint),
        (SessionKind::Qualifying, &r.qualifying),
    ] {
        if let Some(dt) = dt {
            sessions.push(session(kind, dt)?);
        }
    }
    sessions.push(Session {
        kind: SessionKind::Race,
        date,
        start,
    });
    // Chronological; sessions without a time sort by date, then by weekend order.
    sessions.sort_by_key(|s| (s.date, s.start, s.kind));
    Ok(Event {
        season: num("season", &r.season)?,
        round: num("round", &r.round)?,
        name: r.race_name.clone(),
        circuit: circuit(&r.circuit)?,
        date,
        start,
        sprint_weekend: r.sprint.is_some(),
        sessions,
        url: non_empty(&r.url),
    })
}

fn outcome(position_text: &str) -> Outcome {
    match position_text.trim() {
        "R" => Outcome::Retired,
        "D" => Outcome::Disqualified,
        "E" => Outcome::Excluded,
        "W" => Outcome::Withdrawn,
        "F" => Outcome::FailedToQualify,
        t if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) => Outcome::Classified,
        _ => Outcome::NotClassified,
    }
}

pub fn race_result(e: &dto::ResultEntry) -> Result<RaceResult> {
    let fastest_lap = match &e.fastest_lap {
        None => None,
        Some(f) => Some(FastestLap {
            rank: opt_num("FastestLap.rank", f.rank.as_ref())?,
            lap: opt_num("FastestLap.lap", f.lap.as_ref())?,
            time_ms: match f.time.as_ref() {
                Some(t) => opt_lap_time("FastestLap.Time", &t.time)?,
                None => None,
            },
            avg_speed_kph: match &f.average_speed {
                Some(s) if s.units.as_deref().unwrap_or("kph") == "kph" => {
                    Some(num("AverageSpeed", &s.speed)?)
                }
                _ => None,
            },
        }),
    };
    Ok(RaceResult {
        position: num("position", &e.position)?,
        position_text: e.position_text.clone(),
        outcome: outcome(&e.position_text),
        number: opt_num("number", e.number.as_ref())?,
        driver: driver(&e.driver)?,
        team: team(&e.constructor),
        grid: opt_num("grid", e.grid.as_ref())?,
        laps: opt_num("laps", e.laps.as_ref())?,
        status: non_empty(&e.status).unwrap_or_default(),
        points: num("points", &e.points)?,
        time_ms: match &e.time {
            Some(t) => opt_num("Time.millis", t.millis.as_ref())?,
            None => None,
        },
        time_text: e.time.as_ref().and_then(|t| non_empty(&t.time)),
        fastest_lap,
    })
}

pub fn race_results(r: &dto::Race, kind: RaceKind) -> Result<RaceResults> {
    let rows = match kind {
        RaceKind::Race => &r.results,
        RaceKind::Sprint => &r.sprint_results,
    };
    Ok(RaceResults {
        event: event_ref(r)?,
        kind,
        entries: rows.iter().map(race_result).collect::<Result<_>>()?,
    })
}

pub fn qualifying(r: &dto::Race) -> Result<QualifyingResults> {
    let entries = r
        .qualifying_results
        .iter()
        .map(|q| {
            Ok(QualifyingResult {
                position: Some(num("position", &q.position)?),
                number: opt_num("number", q.number.as_ref())?,
                driver: driver(&q.driver)?,
                team: team(&q.constructor),
                q1_ms: opt_lap_time("Q1", &q.q1)?,
                q2_ms: opt_lap_time("Q2", &q.q2)?,
                q3_ms: opt_lap_time("Q3", &q.q3)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(QualifyingResults {
        event: event_ref(r)?,
        session: SessionKind::Qualifying,
        entries,
    })
}

pub fn driver_standings(l: &dto::StandingsList) -> Result<DriverStandings> {
    let entries = l
        .driver_standings
        .iter()
        .map(|s| {
            Ok(DriverStanding {
                position: opt_num("position", s.position.as_ref())?,
                position_text: s.position_text.clone(),
                points: num("points", &s.points)?,
                wins: num("wins", &s.wins)?,
                driver: driver(&s.driver)?,
                teams: s.constructors.iter().map(team).collect(),
            })
        })
        .collect::<Result<_>>()?;
    Ok(DriverStandings {
        season: num("season", &l.season)?,
        round: num("round", &l.round)?,
        entries,
    })
}

pub fn constructor_standings(l: &dto::StandingsList) -> Result<ConstructorStandings> {
    let entries = l
        .constructor_standings
        .iter()
        .map(|s| {
            Ok(ConstructorStanding {
                position: opt_num("position", s.position.as_ref())?,
                position_text: s.position_text.clone(),
                points: num("points", &s.points)?,
                wins: num("wins", &s.wins)?,
                team: team(&s.constructor),
            })
        })
        .collect::<Result<_>>()?;
    Ok(ConstructorStandings {
        season: num("season", &l.season)?,
        round: num("round", &l.round)?,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lap_times() {
        assert_eq!(lap_time_ms("1:21.046"), Some(81_046));
        assert_eq!(lap_time_ms("21.5"), Some(21_500));
        assert_eq!(lap_time_ms("1:31:44.742"), Some(5_504_742));
        assert_eq!(lap_time_ms("30:39.965"), Some(1_839_965));
        for bad in ["", "abc", "1:2x.000", "1.", "1:21.0461", ":21.000"] {
            assert_eq!(lap_time_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn outcomes() {
        assert_eq!(outcome("3"), Outcome::Classified);
        assert_eq!(outcome("R"), Outcome::Retired);
        assert_eq!(outcome("D"), Outcome::Disqualified);
        assert_eq!(outcome("?"), Outcome::NotClassified);
    }

    #[test]
    fn timestamps() {
        let t = timestamp("2025-03-16", Some(&"04:00:00Z".into())).unwrap();
        assert_eq!(t.unwrap().to_string(), "2025-03-16T04:00:00Z");
        assert_eq!(timestamp("1955-01-16", None).unwrap(), None);
        assert!(timestamp("2025-03-16", Some(&"4pm".into())).is_err());
    }
}
