//! The public facade: resolve selectors → fetch (cache-aware) → normalise.

use std::path::PathBuf;
use std::str::FromStr;

use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use schemars::JsonSchema;
use serde::Serialize;

use crate::analysis;
use crate::cache::Cache;
use crate::fetch::{Fetcher, SourceInfo};
use crate::http::Http;
use crate::model::*;
use crate::providers::jolpica::{self, Jolpica};
use crate::providers::openf1::{self, LapRow, OpenF1, StintRow};
use crate::replay::{CarLaps, Replay, Track};
use crate::resolve::{Candidate, pick};
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkMode {
    /// Use fresh cache entries, fetch otherwise; fall back to stale cache on failure.
    Online,
    /// Cache only; a miss is an error.
    Offline,
    /// Always fetch (and update the cache).
    Refresh,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub cache_dir: PathBuf,
    pub network: NetworkMode,
    /// e.g. "f1-cli/0.1.0". Providers require an identifying User-Agent.
    pub user_agent: String,
    /// Override the clock (reproducible runs and tests). `None` = system time.
    pub now: Option<Timestamp>,
    pub jolpica_base_url: String,
    pub openf1_base_url: String,
}

impl EngineConfig {
    pub fn new(cache_dir: PathBuf, user_agent: impl Into<String>) -> Self {
        EngineConfig {
            cache_dir,
            network: NetworkMode::Online,
            user_agent: user_agent.into(),
            now: None,
            jolpica_base_url: jolpica::DEFAULT_BASE_URL.to_owned(),
            openf1_base_url: openf1::DEFAULT_BASE_URL.to_owned(),
        }
    }

    /// Platform cache directory, e.g. `%LOCALAPPDATA%\f1-cli\cache` on Windows.
    pub fn default_cache_dir() -> Option<PathBuf> {
        directories::ProjectDirs::from("", "", "f1-cli").map(|d| d.cache_dir().to_path_buf())
    }
}

/// Season selector. `Default` lets each query pick the sensible season (documented per method).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeasonSel {
    Default,
    /// The current calendar year (explicitly requested).
    Current,
    Year(u16),
}

/// Event selector: `last`, `next`, a round number, or free text ("monza", "italy").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventSel {
    Last,
    Next,
    Round(u8),
    Query(String),
}

impl FromStr for EventSel {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let t = s.trim();
        Ok(match t.to_ascii_lowercase().as_str() {
            "last" | "latest" => EventSel::Last,
            "next" => EventSel::Next,
            _ => match t.parse() {
                Ok(n) => EventSel::Round(n),
                Err(_) => EventSel::Query(t.to_owned()),
            },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Given by the caller.
    Explicit,
    /// Chosen by the engine because the caller gave none.
    Default,
    /// Matched from a free-text selector.
    Matched,
}

/// How one input was resolved, e.g. season=2025 (default: latest season with a completed race).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Resolution {
    pub field: String,
    pub value: String,
    pub how: How,
    /// The caller's raw input, for `matched`; the rule applied, for `default`.
    pub note: Option<String>,
}

/// An engine answer plus provenance.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Sourced<T> {
    pub data: T,
    pub sources: Vec<SourceInfo>,
    pub resolved: Vec<Resolution>,
}

#[derive(Default)]
struct Cx {
    sources: Vec<SourceInfo>,
    resolved: Vec<Resolution>,
}

impl Cx {
    fn note(&mut self, field: &str, value: impl ToString, how: How, note: Option<String>) {
        self.resolved.retain(|r| r.field != field);
        self.resolved.push(Resolution {
            field: field.to_owned(),
            value: value.to_string(),
            how,
            note,
        });
    }

    fn done<T>(mut self, data: T) -> Sourced<T> {
        let mut seen = std::collections::HashSet::new();
        self.sources.retain(|s| seen.insert(s.url.clone()));
        Sourced {
            data,
            sources: self.sources,
            resolved: self.resolved,
        }
    }
}

/// After this long past the scheduled start, a race counts as completed.
const RACE_DURATION: SignedDuration = SignedDuration::from_hours(3);

pub struct Engine {
    jolpica: Jolpica,
    openf1: OpenF1,
    now: Timestamp,
}

impl Engine {
    pub fn new(cfg: EngineConfig) -> Result<Self> {
        let now = cfg.now.unwrap_or_else(Timestamp::now);
        let jolpica = Jolpica {
            f: Fetcher {
                provider: jolpica::PROVIDER,
                license: jolpica::LICENSE,
                base_url: cfg.jolpica_base_url,
                http: Http::new(jolpica::PROVIDER, &cfg.user_agent, jolpica::MIN_INTERVAL),
                cache: Cache::new(&cfg.cache_dir),
                mode: cfg.network,
                now,
            },
        };
        let openf1 = OpenF1 {
            f: Fetcher {
                provider: openf1::PROVIDER,
                license: openf1::LICENSE,
                base_url: cfg.openf1_base_url,
                http: Http::new(openf1::PROVIDER, &cfg.user_agent, openf1::MIN_INTERVAL)
                    .empty_on_404(),
                cache: Cache::new(&cfg.cache_dir),
                mode: cfg.network,
                now,
            },
        };
        Ok(Engine {
            jolpica,
            openf1,
            now,
        })
    }

    pub fn now(&self) -> Timestamp {
        self.now
    }

    pub fn cache(&self) -> &Cache {
        &self.jolpica.f.cache
    }

    /// `Current` becomes an explicit `Year`; everything downstream sees only Default/Year.
    fn norm(&self, s: SeasonSel) -> SeasonSel {
        match s {
            SeasonSel::Current => SeasonSel::Year(self.clock_year()),
            s => s,
        }
    }

    fn clock_year(&self) -> u16 {
        u16::try_from(self.now.to_zoned_datetime(TimeZone::UTC).year()).unwrap_or(0)
    }

    /// When a session can be considered over (start + 3h, or end of its date if untimed).
    fn is_over(&self, date: jiff::civil::Date, start: Option<Timestamp>) -> bool {
        let end = match start {
            Some(t) => t.checked_add(RACE_DURATION).unwrap_or(t),
            None => date
                .tomorrow()
                .ok()
                .and_then(|d| d.to_zoned_datetime(TimeZone::UTC).ok())
                .map(|z| z.timestamp())
                .unwrap_or(Timestamp::MAX),
        };
        end <= self.now
    }

    pub fn event_completed(&self, e: &Event) -> bool {
        self.is_over(e.date, e.start)
    }

    fn calendar_for(&self, season: u16, cx: &mut Cx) -> Result<Calendar> {
        self.jolpica.calendar(season, &mut cx.sources)
    }

    /// Latest completed event of `season`, or (by default) of the most recent season that has one.
    fn latest_completed(&self, season: SeasonSel, cx: &mut Cx) -> Result<Event> {
        let season = self.norm(season);
        let years = match season {
            SeasonSel::Year(y) => vec![y],
            _ => {
                let y = self.clock_year();
                vec![y, y.saturating_sub(1)]
            }
        };
        for y in years {
            let cal = self.calendar_for(y, cx)?;
            if let Some(e) = cal
                .events
                .into_iter()
                .rev()
                .find(|e| self.event_completed(e))
            {
                if season == SeasonSel::Default {
                    cx.note(
                        "season",
                        y,
                        How::Default,
                        Some("latest season with a completed race".into()),
                    );
                } else {
                    cx.note("season", y, How::Explicit, None);
                }
                return Ok(e);
            }
        }
        Err(Error::NotAvailable(match season {
            SeasonSel::Year(y) => format!("no {y} race has been run yet"),
            _ => "no completed race found in the current or previous season".into(),
        }))
    }

    /// Season to use for season-scoped queries: explicit, or the latest season with a completed race.
    fn season(&self, season: SeasonSel, cx: &mut Cx) -> Result<u16> {
        let season = self.norm(season);
        match season {
            SeasonSel::Year(y) => {
                cx.note("season", y, How::Explicit, None);
                Ok(y)
            }
            _ => Ok(self.latest_completed(season, cx)?.season),
        }
    }

    fn resolve_event(&self, season: SeasonSel, sel: &EventSel, cx: &mut Cx) -> Result<Event> {
        let season = self.norm(season);
        let event = match sel {
            EventSel::Last => {
                let e = self.latest_completed(season, cx)?;
                cx.note(
                    "event",
                    e.round,
                    How::Default,
                    Some("latest completed event".into()),
                );
                return Ok(e);
            }
            EventSel::Next => {
                let y = match season {
                    SeasonSel::Year(y) => y,
                    _ => self.clock_year(),
                };
                cx.note(
                    "season",
                    y,
                    if season == SeasonSel::Default {
                        How::Default
                    } else {
                        How::Explicit
                    },
                    None,
                );
                let cal = self.calendar_for(y, cx)?;
                cal.events
                    .into_iter()
                    .find(|e| !self.event_completed(e))
                    .ok_or_else(|| Error::NotAvailable(format!("no upcoming event in {y}")))?
            }
            EventSel::Round(n) => {
                let y = self.season(season, cx)?;
                let cal = self.calendar_for(y, cx)?;
                cal.events
                    .into_iter()
                    .find(|e| e.round == *n)
                    .ok_or_else(|| Error::NotFound {
                        what: "round",
                        query: format!("{n} in {y}"),
                    })?
            }
            EventSel::Query(q) => {
                let y = self.season(season, cx)?;
                let cal = self.calendar_for(y, cx)?;
                let picked = pick(
                    "event",
                    q,
                    cal.events.iter().map(|e| Candidate {
                        item: e,
                        label: format!("{} (round {}, {})", e.circuit.id, e.round, e.name),
                        exact: vec![e.circuit.id.clone()],
                        fuzzy: vec![
                            e.name.clone(),
                            e.circuit.name.clone(),
                            e.circuit.locality.clone(),
                            e.circuit.country.clone(),
                        ],
                    }),
                )?;
                cx.note("event", picked.round, How::Matched, Some(q.clone()));
                return Ok(picked.clone());
            }
        };
        cx.note("event", event.round, How::Explicit, None);
        Ok(event)
    }

    /// Season schedule. Default season: the current calendar year.
    pub fn calendar(&self, season: SeasonSel) -> Result<Sourced<Calendar>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = match season {
            SeasonSel::Year(y) => {
                cx.note("season", y, How::Explicit, None);
                y
            }
            _ => {
                let y = self.clock_year();
                cx.note("season", y, How::Default, Some("current year".into()));
                y
            }
        };
        let cal = self.calendar_for(y, &mut cx)?;
        Ok(cx.done(cal))
    }

    /// The next event that is not yet completed (a weekend in progress counts), looking
    /// into next year's calendar when this year's is done. `None` when none is published.
    pub fn next_event(&self) -> Result<Sourced<Option<Event>>> {
        let mut cx = Cx::default();
        let y = self.clock_year();
        for year in [y, y + 1] {
            let cal = self.calendar_for(year, &mut cx)?;
            if let Some(e) = cal.events.into_iter().find(|e| !self.event_completed(e)) {
                cx.note(
                    "season",
                    year,
                    How::Default,
                    Some("next event not yet completed".into()),
                );
                return Ok(cx.done(Some(e)));
            }
        }
        Ok(cx.done(None))
    }

    /// Default season: latest season with a completed race. Default round: latest published.
    pub fn driver_standings(
        &self,
        season: SeasonSel,
        round: Option<u8>,
    ) -> Result<Sourced<DriverStandings>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let st = self
            .jolpica
            .driver_standings(y, round, &mut cx.sources)?
            .ok_or_else(|| {
                Error::NotAvailable(format!(
                    "no drivers' standings published for {y}{}",
                    round_suffix(round)
                ))
            })?;
        cx.note(
            "round",
            st.round,
            if round.is_some() {
                How::Explicit
            } else {
                How::Default
            },
            None,
        );
        Ok(cx.done(st))
    }

    pub fn constructor_standings(
        &self,
        season: SeasonSel,
        round: Option<u8>,
    ) -> Result<Sourced<ConstructorStandings>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let st = self
            .jolpica
            .constructor_standings(y, round, &mut cx.sources)?
            .ok_or_else(|| {
                let why = if y < 1958 {
                    " (the constructors' championship began in 1958)"
                } else {
                    ""
                };
                Error::NotAvailable(format!(
                    "no constructors' standings published for {y}{}{why}",
                    round_suffix(round)
                ))
            })?;
        cx.note(
            "round",
            st.round,
            if round.is_some() {
                How::Explicit
            } else {
                How::Default
            },
            None,
        );
        Ok(cx.done(st))
    }

    /// Explains an empty result: not run yet, not ingested yet, or absent at the provider.
    fn not_yet(&self, e: &Event, what: &str, kind: SessionKind) -> Error {
        let session = e.sessions.iter().find(|s| s.kind == kind);
        // Old events often list no session times at all; fall back to the race.
        let over = match session {
            Some(s) => self.is_over(s.date, s.start),
            None => self.event_completed(e),
        };
        Error::NotAvailable(if !over {
            let when = session.map_or(e.date, |s| s.date);
            format!(
                "the {} {} {} has not taken place yet (scheduled {when})",
                e.season,
                e.name,
                kind.label().to_lowercase()
            )
        } else if e.season >= self.clock_year() {
            format!(
                "{what} for the {} {} are not published yet",
                e.season, e.name
            )
        } else {
            format!(
                "{what} for the {} {} are not available from the provider",
                e.season, e.name
            )
        })
    }

    pub fn race_results(
        &self,
        season: SeasonSel,
        event: &EventSel,
        kind: RaceKind,
    ) -> Result<Sourced<RaceResults>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        if kind == RaceKind::Sprint && !e.sprint_weekend {
            return Err(Error::NotAvailable(format!(
                "the {} {} was not a sprint weekend",
                e.season, e.name
            )));
        }
        let res = self
            .jolpica
            .race_results(e.season, e.round, kind, &mut cx.sources)?;
        let session = if kind == RaceKind::Sprint {
            SessionKind::Sprint
        } else {
            SessionKind::Race
        };
        match res {
            Some(r) if !r.entries.is_empty() => Ok(cx.done(r)),
            _ => Err(self.not_yet(&e, "results", session)),
        }
    }

    pub fn qualifying(
        &self,
        season: SeasonSel,
        event: &EventSel,
    ) -> Result<Sourced<QualifyingResults>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        match self
            .jolpica
            .qualifying(e.season, e.round, &mut cx.sources)?
        {
            Some(q) if !q.entries.is_empty() => Ok(cx.done(q)),
            _ => Err(self.not_yet(&e, "qualifying results", SessionKind::Qualifying)),
        }
    }

    /// Sprint qualifying (2023 "Sprint Shootout" onwards) from OpenF1; drivers and teams
    /// are mapped to canonical ids through the weekend's Jolpica entry list (car numbers).
    pub fn sprint_qualifying(
        &self,
        season: SeasonSel,
        event: &EventSel,
    ) -> Result<Sourced<QualifyingResults>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let key = self.openf1_session(&e, SessionKind::SprintQualifying, &mut cx)?;
        let rows = self
            .openf1
            .qualifying_classification(key, e.season, &mut cx.sources)?;
        if rows.is_empty() {
            return Err(self.not_yet(
                &e,
                "sprint qualifying results",
                SessionKind::SprintQualifying,
            ));
        }
        let entry_list = self.entry_list(&e, &mut cx)?;
        let mut entries = rows
            .into_iter()
            .map(|r| {
                let (_, driver, team) = entry_list
                    .iter()
                    .find(|(n, ..)| *n == r.driver_number)
                    .ok_or_else(|| {
                        Error::provider(
                            openf1::PROVIDER,
                            format!(
                                "car #{} has no matching entry for the {} {}",
                                r.driver_number, e.season, e.name
                            ),
                        )
                    })?;
                Ok(QualifyingResult {
                    position: r.position,
                    number: Some(r.driver_number),
                    driver: driver.clone(),
                    team: team.clone(),
                    q1_ms: r.segments_ms[0],
                    q2_ms: r.segments_ms[1],
                    q3_ms: r.segments_ms[2],
                })
            })
            .collect::<Result<Vec<_>>>()?;
        entries.sort_by_key(|q| (q.position.is_none(), q.position));
        Ok(cx.done(QualifyingResults {
            event: e.to_ref(),
            session: SessionKind::SprintQualifying,
            entries,
        }))
    }

    /// OpenF1 session key of `kind` at event `e`, after checking the session exists, is
    /// within OpenF1 coverage and has taken place. Matched by session name and UTC date.
    fn openf1_session(&self, e: &Event, kind: SessionKind, cx: &mut Cx) -> Result<u32> {
        let label = kind.label().to_lowercase();
        let Some(s) = e.sessions.iter().find(|s| s.kind == kind) else {
            return Err(Error::NotAvailable(format!(
                "the {} {} had no {label} session",
                e.season, e.name
            )));
        };
        if e.season < openf1::FIRST_SEASON {
            return Err(Error::NotAvailable(format!(
                "{label} session data is available from {} (OpenF1 coverage)",
                openf1::FIRST_SEASON
            )));
        }
        if !self.is_over(s.date, s.start) {
            return Err(self.not_yet(e, &format!("{label} data"), kind));
        }
        self.openf1
            .sessions(e.season, &mut cx.sources)?
            .iter()
            .find(|x| {
                x.name == kind.label() && x.start.to_zoned_datetime(TimeZone::UTC).date() == s.date
            })
            .map(|x| x.key)
            .ok_or_else(|| {
                Error::NotAvailable(format!(
                    "OpenF1 has no {label} session for the {} {}",
                    e.season, e.name
                ))
            })
    }

    fn note_session(cx: &mut Cx, session: Option<SessionKind>) -> SessionKind {
        let kind = session.unwrap_or(SessionKind::Race);
        let how = if session.is_some() {
            How::Explicit
        } else {
            How::Default
        };
        cx.note("session", kind.label(), how, None);
        kind
    }

    /// A driver taking part in event `e`, matched by id, code, car number or name.
    fn resolve_entrant(
        &self,
        e: &Event,
        sel: &str,
        field: &str,
        cx: &mut Cx,
    ) -> Result<(u32, Driver)> {
        let list = self.entry_list(e, cx)?;
        let (n, d, _) = pick(
            "driver",
            sel,
            list.iter().map(|x| Candidate {
                item: x,
                label: format!("{} ({}, #{})", x.1.id, x.1.full_name(), x.0),
                exact: [
                    Some(x.1.id.clone()),
                    x.1.code.clone(),
                    Some(x.0.to_string()),
                ]
                .into_iter()
                .flatten()
                .collect(),
                fuzzy: vec![x.1.family_name.clone(), x.1.full_name()],
            }),
        )?
        .clone();
        cx.note(field, &d.id, How::Matched, Some(sel.to_owned()));
        Ok((n, d))
    }

    /// OpenF1 laps of one car with its stints merged in; race positions from Jolpica.
    fn openf1_laps(
        &self,
        e: &Event,
        kind: SessionKind,
        key: u32,
        (number, driver): (u32, &Driver),
        cx: &mut Cx,
    ) -> Result<Vec<Lap>> {
        let rows = self.openf1.laps(key, number, e.season, &mut cx.sources)?;
        let all = self.openf1.stints(key, e.season, &mut cx.sources)?;
        let stints: Vec<&StintRow> = all.iter().filter(|s| s.driver_number == number).collect();
        let positions = match (kind, rows.is_empty()) {
            (SessionKind::Race, false) => {
                self.jolpica
                    .laps(e.season, e.round, &driver.id, &mut cx.sources)?
            }
            _ => Vec::new(),
        };
        Ok(rows
            .into_iter()
            .map(|r| {
                let position = positions
                    .iter()
                    .find(|p| p.lap == r.lap)
                    .and_then(|p| p.position);
                merge_lap(r, &stints, position)
            })
            .collect())
    }

    /// Session data for a historical replay of a race or sprint (OpenF1, 2023 onwards):
    /// every car's laps, running-order changes, race control and weather. About five
    /// requests on first use, then served from the cache.
    pub fn replay(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Replay>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "replay supports race and sprint sessions only".into(),
            ));
        }
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let cars = self.session_cars(&e, kind, key, &mut cx)?;
        let positions = self
            .openf1
            .positions(key, e.season, &mut cx.sources)?
            .into_iter()
            .map(|p| (p.date, p.driver_number, p.position))
            .collect();
        let race_control = self.openf1.race_control(key, e.season, &mut cx.sources)?;
        let weather = self.openf1.weather(key, e.season, &mut cx.sources)?;
        // Reference path for the map: the fastest timed lap of the session (one request).
        let fastest = cars
            .iter()
            .flat_map(|c: &CarLaps| c.laps.iter().map(move |l| (c.number, l)))
            .filter(|(_, l)| l.lap > 1 && l.pit_out_lap != Some(true) && l.start.is_some())
            .filter_map(|(n, l)| Some((l.time_ms?, n, l)))
            .min_by_key(|x| x.0);
        let track = match fastest {
            Some((ms, n, l)) => {
                let start = l.start.unwrap_or_default();
                let end = start + SignedDuration::from_millis(ms as i64);
                let pts = self
                    .openf1
                    .location(key, n, (start, end), e.season, &mut cx.sources)?;
                (!pts.is_empty()).then(|| Track {
                    points: pts
                        .into_iter()
                        .map(|(t, x, y)| ((t - start).as_millis().max(0) as u64, x, y))
                        .collect(),
                    lap_time_ms: ms,
                    sectors_ms: [l.sector1_ms, l.sector2_ms, l.sector3_ms],
                })
            }
            None => None,
        };
        Ok(cx.done(Replay {
            event: e.to_ref(),
            session: kind,
            cars,
            positions,
            race_control,
            weather,
            track,
        }))
    }

    /// Stints of every car in a session (OpenF1, 2023 onwards).
    pub fn stints(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Stints>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let rows = self.openf1.stints(key, e.season, &mut cx.sources)?;
        if rows.is_empty() {
            return Err(self.not_yet(&e, "stints", kind));
        }
        let list = match self.entry_list(&e, &mut cx) {
            Err(Error::NotAvailable(_)) => Vec::new(),
            r => r?,
        };
        let entries = rows
            .into_iter()
            .map(|r| Stint {
                number: r.stint_number,
                car_number: r.driver_number,
                driver: list
                    .iter()
                    .find(|x| x.0 == r.driver_number)
                    .map(|x| x.1.clone()),
                compound: r.compound,
                lap_start: r.lap_start,
                lap_end: r.lap_end,
                tyre_age_at_start: r.tyre_age_at_start,
            })
            .collect();
        Ok(cx.done(Stints {
            event: e.to_ref(),
            session: kind,
            entries,
        }))
    }

    /// Weather samples of a session (OpenF1, 2023 onwards).
    pub fn weather(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Weather>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let samples = self.openf1.weather(key, e.season, &mut cx.sources)?;
        if samples.is_empty() {
            return Err(self.not_yet(&e, "weather data", kind));
        }
        Ok(cx.done(Weather {
            event: e.to_ref(),
            session: kind,
            samples,
        }))
    }

    /// Race control messages of a session (OpenF1, 2023 onwards).
    pub fn race_control(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<RaceControl>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let messages = self.openf1.race_control(key, e.season, &mut cx.sources)?;
        if messages.is_empty() {
            return Err(self.not_yet(&e, "race control messages", kind));
        }
        Ok(cx.done(RaceControl {
            event: e.to_ref(),
            session: kind,
            messages,
        }))
    }

    /// Clean-lap pace per driver with stint degradation slopes (OpenF1, 2023 onwards).
    /// See [`crate::analysis::METHOD`] for the filter and its limits.
    pub fn pace(
        &self,
        drivers: &[String],
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Pace>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let neutral = analysis::neutralised_laps(&self.openf1.race_control(
            key,
            e.season,
            &mut cx.sources,
        )?);
        let out: Vec<DriverPace> = self
            .drivers_laps(&e, kind, key, drivers, &mut cx)?
            .into_iter()
            .map(|(_, d, laps)| analysis::driver_pace(d, &laps, &neutral))
            .collect();
        let median_delta_ms = match out.as_slice() {
            [a, b] => a
                .median_ms
                .zip(b.median_ms)
                .map(|(x, y)| x as i64 - y as i64),
            _ => None,
        };
        Ok(cx.done(Pace {
            event: e.to_ref(),
            session: kind,
            drivers: out,
            median_delta_ms,
            method: analysis::METHOD.iter().map(|s| s.to_string()).collect(),
        }))
    }

    /// Every car's laps in a session, with tyres, in car-number order.
    fn session_cars(
        &self,
        e: &Event,
        kind: SessionKind,
        key: u32,
        cx: &mut Cx,
    ) -> Result<Vec<CarLaps>> {
        let rows = self.openf1.session_laps(key, e.season, &mut cx.sources)?;
        if rows.is_empty() {
            return Err(self.not_yet(e, "lap data", kind));
        }
        let stints = self.openf1.stints(key, e.season, &mut cx.sources)?;
        let list = self.entry_list(e, cx)?;
        let mut cars: Vec<CarLaps> = Vec::new();
        for (n, r) in rows {
            let own: Vec<&StintRow> = stints.iter().filter(|s| s.driver_number == n).collect();
            let lap = merge_lap(r, &own, None);
            match cars.last_mut() {
                Some(c) if c.number == n => c.laps.push(lap),
                _ => cars.push(CarLaps::new(
                    n,
                    list.iter().find(|x| x.0 == n).map(|x| x.1.clone()),
                    vec![lap],
                )),
            }
        }
        // Recompute lap ends now that each car has all its laps.
        Ok(cars
            .into_iter()
            .map(|c| CarLaps::new(c.number, c.driver, c.laps))
            .collect())
    }

    /// Fits a lap-time model to a race and runs the driver's actual strategy and a
    /// proposed one through it (see `sim` and [`analysis::SIM_METHOD`]).
    #[allow(clippy::too_many_arguments)]
    pub fn simulate(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
        driver: &str,
        pit_laps: &[u32],
        compounds: Option<&[String]>,
        runs: u32,
        seed: u64,
        safety_cars: bool,
    ) -> Result<Sourced<Simulation>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "simulate supports race and sprint sessions only".into(),
            ));
        }
        if runs == 0 {
            return Err(Error::Usage("runs must be at least 1".into()));
        }
        let (number, d) = self.resolve_entrant(&e, driver, "driver", &mut cx)?;
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let cars = self.session_cars(&e, kind, key, &mut cx)?;
        let neutral = analysis::neutralised_laps(&self.openf1.race_control(
            key,
            e.season,
            &mut cx.sources,
        )?);
        let input = analysis::SimInput {
            pit_laps,
            compounds,
            runs,
            seed,
            safety_cars,
        };
        let sim = analysis::simulation(e.to_ref(), kind, d, number, &cars, &neutral, &input)?;
        Ok(cx.done(sim))
    }

    /// Searches pit strategies for one driver through the race's fitted model (see
    /// [`analysis::OPTIMIZE_METHOD`]).
    #[allow(clippy::too_many_arguments)]
    pub fn optimize_strategy(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
        driver: &str,
        runs: u32,
        seed: u64,
        safety_cars: bool,
    ) -> Result<Sourced<StrategyOptimization>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "optimize supports race and sprint sessions only".into(),
            ));
        }
        if runs == 0 {
            return Err(Error::Usage("runs must be at least 1".into()));
        }
        let (number, d) = self.resolve_entrant(&e, driver, "driver", &mut cx)?;
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let cars = self.session_cars(&e, kind, key, &mut cx)?;
        let neutral = analysis::neutralised_laps(&self.openf1.race_control(
            key,
            e.season,
            &mut cx.sources,
        )?);
        let opt = analysis::optimization(
            e.to_ref(),
            kind,
            d,
            number,
            &cars,
            &neutral,
            runs,
            seed,
            safety_cars,
        )?;
        Ok(cx.done(opt))
    }

    /// Fits the `simulate` model on the start of a race and checks it on the rest (see
    /// [`analysis::BACKTEST_METHOD`]).
    pub fn backtest(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
        fit_share: f64,
        runs: u32,
        seed: u64,
    ) -> Result<Sourced<Backtest>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "backtest supports race and sprint sessions only".into(),
            ));
        }
        if runs == 0 || !(0.0..1.0).contains(&fit_share) {
            return Err(Error::Usage(
                "runs must be at least 1 and --fit-share between 0 and 1".into(),
            ));
        }
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let cars = self.session_cars(&e, kind, key, &mut cx)?;
        let neutral = analysis::neutralised_laps(&self.openf1.race_control(
            key,
            e.season,
            &mut cx.sources,
        )?);
        let b = analysis::backtest(e.to_ref(), kind, &cars, &neutral, fit_share, runs, seed)?;
        Ok(cx.done(b))
    }

    /// Laps of each named driver in a session; errors if one is named twice or has no laps.
    fn drivers_laps(
        &self,
        e: &Event,
        kind: SessionKind,
        key: u32,
        drivers: &[String],
        cx: &mut Cx,
    ) -> Result<Vec<(u32, Driver, Vec<Lap>)>> {
        if drivers.is_empty() {
            return Err(Error::Usage("name at least one driver".into()));
        }
        // Resolve every selector before fetching, so a typo costs no requests.
        let mut picked: Vec<(u32, Driver)> = Vec::new();
        for (i, sel) in drivers.iter().enumerate() {
            let field = if drivers.len() == 1 {
                "driver".to_owned()
            } else {
                format!("driver_{}", i + 1)
            };
            let (n, d) = self.resolve_entrant(e, sel, &field, cx)?;
            if picked.iter().any(|p| p.1.id == d.id) {
                return Err(Error::Usage(format!("{} is named twice", d.id)));
            }
            picked.push((n, d));
        }
        let mut out = Vec::new();
        for (n, d) in picked {
            let laps = self.openf1_laps(e, kind, key, (n, &d), cx)?;
            if laps.is_empty() {
                return Err(self.not_yet(e, &format!("lap times of {}", d.id), kind));
            }
            out.push((n, d, laps));
        }
        Ok(out)
    }

    /// Best sectors, ideal lap and speed trap per driver (OpenF1, 2023 onwards).
    pub fn sectors(
        &self,
        drivers: &[String],
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Sectors>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let out: Vec<DriverSectors> = self
            .drivers_laps(&e, kind, key, drivers, &mut cx)?
            .into_iter()
            .map(|(_, d, laps)| analysis::driver_sectors(d, &laps))
            .collect();
        let delta = match out.as_slice() {
            [a, b] => {
                let d = |x: Option<u64>, y: Option<u64>| x.zip(y).map(|(x, y)| x as i64 - y as i64);
                let s = |x: Option<SectorTime>| x.map(|s| s.ms);
                Some(SectorDelta {
                    sector1_ms: d(s(a.sector1), s(b.sector1)),
                    sector2_ms: d(s(a.sector2), s(b.sector2)),
                    sector3_ms: d(s(a.sector3), s(b.sector3)),
                    ideal_lap_ms: d(a.ideal_lap_ms, b.ideal_lap_ms),
                    best_lap_ms: d(a.best_lap_ms, b.best_lap_ms),
                })
            }
            _ => None,
        };
        Ok(cx.done(Sectors {
            event: e.to_ref(),
            session: kind,
            drivers: out,
            delta,
            method: analysis::SECTORS_METHOD
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }))
    }

    /// Gap to the leader and to the car ahead at the end of each lap, per driver (OpenF1
    /// intervals, races and sprints, 2023 onwards). One intervals request per driver.
    pub fn gaps(
        &self,
        drivers: &[String],
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<Gaps>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "gaps exist for race and sprint sessions only".into(),
            ));
        }
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let mut out = Vec::new();
        for (n, d, laps) in self.drivers_laps(&e, kind, key, drivers, &mut cx)? {
            let rows = self.openf1.intervals(key, n, e.season, &mut cx.sources)?;
            if rows.is_empty() {
                return Err(self.not_yet(&e, &format!("gaps of {}", d.id), kind));
            }
            let laps = laps
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    // Lap end: start plus lap time, else the next lap's start.
                    let end = l
                        .start
                        .zip(l.time_ms)
                        .map(|(s, ms)| s + SignedDuration::from_millis(ms as i64))
                        .or_else(|| laps.get(i + 1).and_then(|x| x.start));
                    // Samples up to the lap end; OpenF1 sometimes publishes a null field, so
                    // each field takes its last published value.
                    let upto = &rows[..end.map_or(0, |t| rows.partition_point(|r| r.time <= t))];
                    let leader = upto.iter().rev().find_map(|r| r.gap_to_leader);
                    let ahead = upto.iter().rev().find_map(|r| r.interval);
                    let ms = |g: Option<openf1::Gap>| match g {
                        Some(openf1::Gap::Ms(x)) => Some(x),
                        _ => None,
                    };
                    GapLap {
                        lap: l.lap,
                        position: l.position,
                        gap_to_leader_ms: ms(leader),
                        laps_down: match leader {
                            Some(openf1::Gap::Laps(x)) => Some(x),
                            _ => None,
                        },
                        interval_ms: ms(ahead),
                    }
                })
                .collect();
            out.push(DriverGaps { driver: d, laps });
        }
        Ok(cx.done(Gaps {
            event: e.to_ref(),
            session: kind,
            drivers: out,
            method: analysis::GAPS_METHOD
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }))
    }

    /// Overtakes of a race or sprint (OpenF1, 2023 onwards), optionally of one driver.
    /// shortcut: no lap numbers (OpenF1 gives times only); mapping times to laps needs every
    /// car's laps, one request each. Add if users ask.
    pub fn overtakes(
        &self,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
        driver: Option<&str>,
    ) -> Result<Sourced<Overtakes>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        if !matches!(kind, SessionKind::Race | SessionKind::Sprint) {
            return Err(Error::Usage(
                "overtakes exist for race and sprint sessions only".into(),
            ));
        }
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let only = driver
            .map(|sel| self.resolve_entrant(&e, sel, "driver", &mut cx))
            .transpose()?
            .map(|x| x.0);
        let rows = self.openf1.overtakes(key, e.season, &mut cx.sources)?;
        if rows.is_empty() {
            return Err(self.not_yet(&e, "overtakes", kind));
        }
        let list = self.entry_list(&e, &mut cx)?;
        let who = |n: u32| list.iter().find(|x| x.0 == n).map(|x| x.1.clone());
        let mut cars: Vec<u32> = rows
            .iter()
            .flat_map(|r| [r.overtaking_driver_number, r.overtaken_driver_number])
            .filter(|&n| only.is_none_or(|o| o == n))
            .collect();
        cars.sort_unstable();
        cars.dedup();
        let mut by_driver: Vec<OvertakeTally> = cars
            .into_iter()
            .map(|n| OvertakeTally {
                car_number: n,
                driver: who(n),
                made: rows
                    .iter()
                    .filter(|r| r.overtaking_driver_number == n)
                    .count() as u32,
                lost: rows
                    .iter()
                    .filter(|r| r.overtaken_driver_number == n)
                    .count() as u32,
            })
            .collect();
        by_driver.sort_by_key(|t| (std::cmp::Reverse(t.made), t.lost, t.car_number));
        let involves = |a: u32, b: u32| only.is_none_or(|n| n == a || n == b);
        let overtakes = rows
            .into_iter()
            .filter(|r| involves(r.overtaking_driver_number, r.overtaken_driver_number))
            .map(|r| Overtake {
                time: r.date,
                position: r.position,
                overtaking_car: r.overtaking_driver_number,
                overtaking: who(r.overtaking_driver_number),
                overtaken_car: r.overtaken_driver_number,
                overtaken: who(r.overtaken_driver_number),
            })
            .collect();
        Ok(cx.done(Overtakes {
            event: e.to_ref(),
            session: kind,
            overtakes,
            by_driver,
            method: analysis::OVERTAKES_METHOD
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }))
    }

    /// One lap's car telemetry with distance; with `vs`, the delta to another driver's lap
    /// at equal distance. Lap: `lap` if given, else each driver's fastest timed lap.
    /// Costs one car_data request per driver on top of the laps.
    pub fn telemetry(
        &self,
        driver: &str,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
        lap: Option<u32>,
        vs: Option<&str>,
    ) -> Result<Sourced<LapTelemetry>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let key = self.openf1_session(&e, kind, &mut cx)?;
        let mut main = self.lap_trace(&e, kind, key, (driver, "driver"), lap, &mut cx)?;
        let vs = match vs {
            Some(v) => {
                let other = self.lap_trace(&e, kind, key, (v, "vs"), lap, &mut cx)?;
                if other.driver.id == main.driver.id {
                    return Err(Error::Usage(format!(
                        "--vs names {} again",
                        other.driver.id
                    )));
                }
                analysis::fill_delta(
                    &mut main.samples,
                    main.lap_time_ms,
                    &other.samples,
                    other.lap_time_ms,
                );
                Some(other)
            }
            None => None,
        };
        Ok(cx.done(LapTelemetry {
            event: e.to_ref(),
            session: kind,
            lap: main,
            vs,
            method: analysis::TELEMETRY_METHOD
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }))
    }

    fn lap_trace(
        &self,
        e: &Event,
        kind: SessionKind,
        key: u32,
        (sel, field): (&str, &str),
        lap: Option<u32>,
        cx: &mut Cx,
    ) -> Result<LapTrace> {
        let (n, d) = self.resolve_entrant(e, sel, field, cx)?;
        let laps = self.openf1_laps(e, kind, key, (n, &d), cx)?;
        let l = match lap {
            Some(k) => laps.iter().find(|l| l.lap == k).ok_or_else(|| {
                Error::NotAvailable(format!("{} has no lap {k} in this session", d.id))
            })?,
            None => laps
                .iter()
                .filter(|l| l.time_ms.is_some() && l.pit_out_lap != Some(true))
                .min_by_key(|l| l.time_ms)
                .ok_or_else(|| {
                    Error::NotAvailable(format!("{} has no timed lap in this session", d.id))
                })?,
        };
        let how = if lap.is_some() {
            How::Explicit
        } else {
            How::Default
        };
        let note = lap.is_none().then(|| "fastest timed lap".to_owned());
        cx.note(&format!("{field}_lap"), l.lap, how, note);
        let (Some(start), Some(ms)) = (l.start, l.time_ms) else {
            return Err(Error::NotAvailable(format!(
                "lap {} of {} has no start time or lap time",
                l.lap, d.id
            )));
        };
        let end = start
            .checked_add(SignedDuration::from_millis(ms as i64))
            .map_err(|_| Error::provider(openf1::PROVIDER, "lap end out of range"))?;
        let raw = self
            .openf1
            .car_data(key, n, (start, end), e.season, &mut cx.sources)?;
        if raw.is_empty() {
            return Err(Error::NotAvailable(format!(
                "no car data for lap {} of {}",
                l.lap, d.id
            )));
        }
        let mut samples: Vec<TelemetrySample> = raw
            .into_iter()
            .map(|r| TelemetrySample {
                time: r.time,
                elapsed_ms: 0,
                distance_m: 0.0,
                speed_kph: r.speed_kph,
                rpm: r.rpm,
                gear: r.gear,
                throttle_pct: r.throttle_pct,
                brake: r.brake,
                drs_open: r.drs.map(|c| matches!(c, 10 | 12 | 14)),
                delta_ms: None,
            })
            .collect();
        analysis::integrate_distance(start, &mut samples);
        Ok(LapTrace {
            driver: d,
            lap: l.lap,
            lap_time_ms: l.time_ms,
            compound: l.compound.clone(),
            samples,
        })
    }

    /// Car number → (driver, team) for an event, from the weekend's Jolpica classifications.
    ///
    /// shortcut: when nothing of this weekend is classified yet (right after Friday sprint
    /// qualifying), falls back to the previous round's race entries; upgrade to an explicit
    /// OpenF1 `drivers` → canonical id mapping if mid-season swaps make that wrong.
    fn entry_list(&self, e: &Event, cx: &mut Cx) -> Result<Vec<(u32, Driver, Team)>> {
        let from_race = |r: Option<RaceResults>| -> Vec<(u32, Driver, Team)> {
            r.map(|r| {
                r.entries
                    .into_iter()
                    .filter_map(|x| Some((x.number?, x.driver, x.team)))
                    .collect()
            })
            .unwrap_or_default()
        };
        let candidates = [
            from_race(self.jolpica.race_results(
                e.season,
                e.round,
                RaceKind::Sprint,
                &mut cx.sources,
            )?),
            self.jolpica
                .qualifying(e.season, e.round, &mut cx.sources)?
                .map(|q| {
                    q.entries
                        .into_iter()
                        .filter_map(|x| Some((x.number?, x.driver, x.team)))
                        .collect()
                })
                .unwrap_or_default(),
        ];
        if let Some(list) = candidates.into_iter().find(|l| !l.is_empty()) {
            return Ok(list);
        }
        if e.round > 1 {
            let prev = from_race(self.jolpica.race_results(
                e.season,
                e.round - 1,
                RaceKind::Race,
                &mut cx.sources,
            )?);
            if !prev.is_empty() {
                return Ok(prev);
            }
        }
        Err(Error::NotAvailable(format!(
            "no entry list available yet for the {} {}",
            e.season, e.name
        )))
    }

    /// Selectors: code ("NOR"), id ("norris"), permanent number, surname or name substring,
    /// among the drivers of `season` (default: latest season with a completed race).
    pub fn driver(&self, sel: &str, season: SeasonSel) -> Result<Sourced<DriverProfile>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let d = self.resolve_driver(y, sel, "driver", &mut cx)?;
        let standing = self
            .jolpica
            .driver_standings(y, None, &mut cx.sources)?
            .and_then(|s| s.entries.into_iter().find(|e| e.driver.id == d.id));
        Ok(cx.done(DriverProfile {
            season: y,
            position: standing.as_ref().and_then(|s| s.position),
            points: standing.as_ref().map(|s| s.points),
            wins: standing.as_ref().map(|s| s.wins),
            teams: standing.map(|s| s.teams).unwrap_or_default(),
            driver: d,
        }))
    }

    fn resolve_driver(&self, y: u16, sel: &str, field: &str, cx: &mut Cx) -> Result<Driver> {
        let drivers = self.jolpica.season_drivers(y, &mut cx.sources)?;
        let d = pick(
            "driver",
            sel,
            drivers.iter().map(|d| Candidate {
                item: d,
                label: format!("{} ({})", d.id, d.full_name()),
                exact: [
                    Some(d.id.clone()),
                    d.code.clone(),
                    d.permanent_number.map(|n| n.to_string()),
                ]
                .into_iter()
                .flatten()
                .collect(),
                fuzzy: vec![d.family_name.clone(), d.full_name()],
            }),
        )?
        .clone();
        cx.note(field, &d.id, How::Matched, Some(sel.to_owned()));
        Ok(d)
    }

    pub fn team(&self, sel: &str, season: SeasonSel) -> Result<Sourced<TeamProfile>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let t = self.resolve_team(y, sel, &mut cx)?;
        let standing = self
            .jolpica
            .constructor_standings(y, None, &mut cx.sources)?
            .and_then(|s| s.entries.into_iter().find(|e| e.team.id == t.id));
        let drivers = self.jolpica.team_drivers(y, &t.id, &mut cx.sources)?;
        Ok(cx.done(TeamProfile {
            season: y,
            position: standing.as_ref().and_then(|s| s.position),
            points: standing.as_ref().map(|s| s.points),
            wins: standing.as_ref().map(|s| s.wins),
            drivers,
            team: t,
        }))
    }

    fn resolve_team(&self, y: u16, sel: &str, cx: &mut Cx) -> Result<Team> {
        let teams = self.jolpica.season_teams(y, &mut cx.sources)?;
        let t = pick(
            "team",
            sel,
            teams.iter().map(|t| Candidate {
                item: t,
                label: format!("{} ({})", t.id, t.name),
                exact: vec![t.id.clone()],
                fuzzy: vec![t.name.clone()],
            }),
        )?
        .clone();
        cx.note("team", &t.id, How::Matched, Some(sel.to_owned()));
        Ok(t)
    }

    /// Season-by-season record and career totals. The driver is matched among the drivers
    /// of `season` (default: latest season with a completed race); pass an older season to
    /// find retired drivers. Costs one request per season on first use.
    pub fn driver_career(&self, sel: &str, season: SeasonSel) -> Result<Sourced<DriverCareer>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let d = self.resolve_driver(y, sel, "driver", &mut cx)?;
        let subject = format!("drivers/{}", d.id);
        let mut seasons = Vec::new();
        for y in self.jolpica.seasons_of(&subject, &mut cx.sources)? {
            let st = self
                .jolpica
                .driver_season_standing(y, &d.id, &mut cx.sources)?;
            seasons.push(SeasonRecord {
                season: y,
                position: st.as_ref().and_then(|s| s.position),
                points: st.as_ref().map(|s| s.points),
                wins: st.as_ref().map(|s| s.wins),
                teams: st.map(|s| s.teams).unwrap_or_default(),
            });
        }
        let totals = self.career_totals(&subject, &seasons, &mut cx)?;
        Ok(cx.done(DriverCareer {
            driver: d,
            totals,
            seasons,
        }))
    }

    /// Team counterpart of [`Engine::driver_career`].
    pub fn team_career(&self, sel: &str, season: SeasonSel) -> Result<Sourced<TeamCareer>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let t = self.resolve_team(y, sel, &mut cx)?;
        let subject = format!("constructors/{}", t.id);
        let mut seasons = Vec::new();
        for y in self.jolpica.seasons_of(&subject, &mut cx.sources)? {
            let st = if y < 1958 {
                None
            } else {
                self.jolpica
                    .team_season_standing(y, &t.id, &mut cx.sources)?
            };
            seasons.push(SeasonRecord {
                season: y,
                position: st.as_ref().and_then(|s| s.position),
                points: st.as_ref().map(|s| s.points),
                wins: st.as_ref().map(|s| s.wins),
                teams: Vec::new(),
            });
        }
        let totals = self.career_totals(&subject, &seasons, &mut cx)?;
        Ok(cx.done(TeamCareer {
            team: t,
            totals,
            seasons,
        }))
    }

    fn career_totals(
        &self,
        subject: &str,
        seasons: &[SeasonRecord],
        cx: &mut Cx,
    ) -> Result<CareerTotals> {
        let mut titles = 0;
        for s in seasons.iter().filter(|s| s.position == Some(1)) {
            if self.season_over(s.season, cx)? {
                titles += 1;
            }
        }
        let mut total = |p: &str| {
            self.jolpica
                .total(&format!("{subject}/{p}"), &mut cx.sources)
        };
        let wins = total("results/1")?;
        Ok(CareerTotals {
            seasons: seasons.len() as u32,
            titles,
            entries: total("races")?,
            wins,
            podiums: wins + total("results/2")? + total("results/3")?,
            pole_starts: total("grid/1/results")?,
        })
    }

    fn season_over(&self, y: u16, cx: &mut Cx) -> Result<bool> {
        if y < self.clock_year() {
            return Ok(true);
        }
        let cal = self.calendar_for(y, cx)?;
        Ok(cal.events.last().is_some_and(|e| self.event_completed(e)))
    }

    /// Season head-to-head of two drivers, grand prix by grand prix.
    pub fn compare(&self, a: &str, b: &str, season: SeasonSel) -> Result<Sourced<Comparison>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let da = self.resolve_driver(y, a, "driver_a", &mut cx)?;
        let db = self.resolve_driver(y, b, "driver_b", &mut cx)?;
        if da.id == db.id {
            return Err(Error::Usage(format!(
                "\"{a}\" and \"{b}\" are the same driver"
            )));
        }
        let ra = self.h2h_entries(y, &da.id, &mut cx)?;
        let rb = self.h2h_entries(y, &db.id, &mut cx)?;
        let mut events: Vec<EventRef> = ra.iter().chain(&rb).map(|(e, _)| e.clone()).collect();
        events.sort_by_key(|e| e.round);
        events.dedup_by_key(|e| e.round);
        if events.is_empty() {
            return Err(Error::NotAvailable(format!(
                "no {y} grand prix results for {} or {}",
                da.id, db.id
            )));
        }
        let find = |v: &[(EventRef, H2hEntry)], round: u8| {
            v.iter()
                .find(|(e, _)| e.round == round)
                .map(|(_, x)| x.clone())
        };
        let races: Vec<H2hRace> = events
            .into_iter()
            .map(|e| H2hRace {
                a: find(&ra, e.round),
                b: find(&rb, e.round),
                event: e,
            })
            .collect();
        let standings = self.jolpica.driver_standings(y, None, &mut cx.sources)?;
        let summary = |d: Driver,
                       mine: fn(&H2hRace) -> Option<&H2hEntry>,
                       theirs: fn(&H2hRace) -> Option<&H2hEntry>| {
            let st = standings
                .as_ref()
                .and_then(|s| s.entries.iter().find(|x| x.driver.id == d.id));
            let count = |f: &dyn Fn(&H2hEntry, Option<&H2hEntry>) -> bool| {
                races
                    .iter()
                    .filter(|r| mine(r).is_some_and(|m| f(m, theirs(r))))
                    .count() as u32
            };
            H2hDriver {
                position: st.and_then(|s| s.position),
                points: st.map(|s| s.points),
                wins: count(&|m, _| m.position_text == "1"),
                podiums: count(&|m, _| matches!(m.position_text.as_str(), "1" | "2" | "3")),
                races_ahead: count(&|m, t| t.is_some_and(|t| m.position < t.position)),
                qualifying_ahead: count(
                    &|m, t| matches!((m.qualifying, t.and_then(|t| t.qualifying)), (Some(x), Some(y)) if x < y),
                ),
                driver: d,
            }
        };
        let a = summary(da, |r| r.a.as_ref(), |r| r.b.as_ref());
        let b = summary(db, |r| r.b.as_ref(), |r| r.a.as_ref());
        Ok(cx.done(Comparison {
            season: y,
            a,
            b,
            races,
        }))
    }

    /// One driver's grands prix of a season, with qualifying position (first entry per round).
    fn h2h_entries(&self, y: u16, id: &str, cx: &mut Cx) -> Result<Vec<(EventRef, H2hEntry)>> {
        let quali = self.jolpica.qualifying_at(
            &format!("{y}/drivers/{id}/qualifying"),
            y,
            &mut cx.sources,
        )?;
        let mut out: Vec<(EventRef, H2hEntry)> = Vec::new();
        for (ev, r) in self.jolpica.result_rows(
            &format!("{y}/drivers/{id}/results"),
            Some(y),
            &mut cx.sources,
        )? {
            if out.iter().any(|(e, _)| e.round == ev.round) {
                continue; // shared drives (1950s): keep the first car
            }
            let qualifying = quali
                .iter()
                .find(|q| q.event.round == ev.round)
                .and_then(|q| q.entries.first())
                .and_then(|q| q.position);
            out.push((
                ev,
                H2hEntry {
                    qualifying,
                    grid: r.grid,
                    position: r.position,
                    position_text: r.position_text,
                    points: r.points,
                },
            ));
        }
        Ok(out)
    }

    /// All-time leaders. Season-less: cached for a day. Requests: wins and pole starts
    /// about 12 pages each, podiums about 36.
    pub fn records(
        &self,
        kind: RecordKind,
        teams: bool,
        limit: Option<usize>,
    ) -> Result<Sourced<Records>> {
        let mut cx = Cx::default();
        let paths: &[&str] = match kind {
            RecordKind::Wins => &["results/1"],
            RecordKind::PoleStarts => &["grid/1/results"],
            RecordKind::Podiums => &["results/1", "results/2", "results/3"],
        };
        let mut counts: std::collections::HashMap<String, (String, u32)> = Default::default();
        for p in paths {
            for (_, r) in self.jolpica.result_rows(p, None, &mut cx.sources)? {
                let (id, name) = if teams {
                    (r.team.id, r.team.name)
                } else {
                    (r.driver.id.clone(), r.driver.full_name())
                };
                counts.entry(id).or_insert((name, 0)).1 += 1;
            }
        }
        let mut entries = rank(
            counts
                .into_iter()
                .map(|(id, (name, count))| (id, name, count))
                .collect(),
        );
        if let Some(n) = limit {
            entries.retain(|e| e.rank as usize <= n); // keeps ties at the cut
        }
        Ok(cx.done(Records {
            kind,
            teams,
            entries,
        }))
    }

    /// One driver's laps in a session. 2023 onwards: OpenF1, any session, with sectors,
    /// speed trap and tyres (race positions from Jolpica). Earlier: Jolpica, races from 1996.
    pub fn laps(
        &self,
        driver: &str,
        season: SeasonSel,
        event: &EventSel,
        session: Option<SessionKind>,
    ) -> Result<Sourced<DriverLaps>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        let kind = Self::note_session(&mut cx, session);
        let (d, laps) = if e.season >= openf1::FIRST_SEASON {
            let key = self.openf1_session(&e, kind, &mut cx)?;
            let (n, d) = self.resolve_entrant(&e, driver, "driver", &mut cx)?;
            let laps = self.openf1_laps(&e, kind, key, (n, &d), &mut cx)?;
            (d, laps)
        } else if kind != SessionKind::Race {
            return Err(Error::NotAvailable(format!(
                "{} laps are available from {} (OpenF1 coverage); race laps from 1996",
                kind.label().to_lowercase(),
                openf1::FIRST_SEASON
            )));
        } else if e.season < 1996 {
            return Err(Error::NotAvailable(
                "lap times are available from 1996".into(),
            ));
        } else {
            let d = self.resolve_driver(e.season, driver, "driver", &mut cx)?;
            let laps = self
                .jolpica
                .laps(e.season, e.round, &d.id, &mut cx.sources)?;
            (d, laps)
        };
        if laps.is_empty() {
            return Err(self.not_yet(&e, &format!("lap times of {}", d.id), kind));
        }
        Ok(cx.done(DriverLaps {
            event: e.to_ref(),
            session: kind,
            driver: d,
            laps,
        }))
    }

    /// Pit stops of a race (provider coverage: 2011 onwards).
    pub fn pit_stops(&self, season: SeasonSel, event: &EventSel) -> Result<Sourced<PitStops>> {
        let season = self.norm(season);
        let mut cx = Cx::default();
        let e = self.resolve_event(season, event, &mut cx)?;
        if e.season < 2011 {
            return Err(Error::NotAvailable(
                "pit stop data is available from 2011".into(),
            ));
        }
        let rows = self.jolpica.pit_stops(e.season, e.round, &mut cx.sources)?;
        if rows.is_empty() {
            return Err(self.not_yet(&e, "pit stops", SessionKind::Race));
        }
        let drivers: Vec<Driver> = self
            .jolpica
            .race_results(e.season, e.round, RaceKind::Race, &mut cx.sources)?
            .map(|r| r.entries.into_iter().map(|x| x.driver).collect())
            .unwrap_or_default();
        let mut entries = rows
            .into_iter()
            .map(|(id, stop, lap, duration_ms)| {
                let driver = drivers
                    .iter()
                    .find(|d| d.id == id)
                    .cloned()
                    .ok_or_else(|| {
                        Error::provider(
                            jolpica::PROVIDER,
                            format!("pit stop of {id}, who has no race result"),
                        )
                    })?;
                Ok(PitStop {
                    driver,
                    stop,
                    lap,
                    duration_ms,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        entries.sort_by_key(|p| p.lap);
        Ok(cx.done(PitStops {
            event: e.to_ref(),
            entries,
        }))
    }

    /// Fills the cache with a season: calendar, final standings and, per completed round,
    /// results, qualifying, sprint and pit stops (laps are left out: ~14 pages per race).
    /// Fresh entries are not fetched again, so an interrupted run resumes where it stopped.
    /// `progress(done, total)` is called after each step.
    pub fn download_season(
        &self,
        season: SeasonSel,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Sourced<DownloadReport>> {
        enum Step {
            Results(u8),
            Sprint(u8),
            Qualifying(u8),
            PitStops(u8),
            Standings,
        }
        let season = self.norm(season);
        let mut cx = Cx::default();
        let y = self.season(season, &mut cx)?;
        let cal = self.calendar_for(y, &mut cx)?;
        let done: Vec<&Event> = cal
            .events
            .iter()
            .filter(|e| self.event_completed(e))
            .collect();
        let mut steps = vec![Step::Standings];
        for e in &done {
            steps.extend([Step::Results(e.round), Step::Qualifying(e.round)]);
            if e.sprint_weekend {
                steps.push(Step::Sprint(e.round));
            }
            if y >= 2011 {
                steps.push(Step::PitStops(e.round));
            }
        }
        let s = &mut cx.sources;
        for (i, step) in steps.iter().enumerate() {
            match *step {
                Step::Results(r) => drop(self.jolpica.race_results(y, r, RaceKind::Race, s)?),
                Step::Sprint(r) => drop(self.jolpica.race_results(y, r, RaceKind::Sprint, s)?),
                Step::Qualifying(r) => drop(self.jolpica.qualifying(y, r, s)?),
                Step::PitStops(r) => drop(self.jolpica.pit_stops(y, r, s)?),
                Step::Standings => {
                    self.jolpica.driver_standings(y, None, s)?;
                    if y >= 1958 {
                        self.jolpica.constructor_standings(y, None, s)?;
                    }
                }
            }
            progress(i + 1, steps.len());
        }
        let report = DownloadReport {
            season: y,
            rounds: done.len() as u32,
            requests: cx.sources.len() as u32,
            fetched: cx.sources.iter().filter(|s| !s.from_cache).count() as u32,
        };
        Ok(cx.done(report))
    }

    pub fn circuit(&self, sel: &str) -> Result<Sourced<CircuitProfile>> {
        let mut cx = Cx::default();
        let circuits = self.jolpica.circuits(&mut cx.sources)?;
        let c = pick(
            "circuit",
            sel,
            circuits.iter().map(|c| Candidate {
                item: c,
                label: format!("{} ({}, {})", c.id, c.locality, c.country),
                exact: vec![c.id.clone()],
                fuzzy: vec![c.name.clone(), c.locality.clone(), c.country.clone()],
            }),
        )?
        .clone();
        cx.note("circuit", &c.id, How::Matched, Some(sel.to_owned()));
        let winners = self.jolpica.circuit_winners(&c.id, &mut cx.sources)?;
        Ok(cx.done(CircuitProfile {
            circuit: c,
            winners,
        }))
    }
}

/// Sorts by count (then name) and assigns competition ranks: 1, 2, 2, 4.
/// An OpenF1 lap with its tyre from the car's stints.
fn merge_lap(r: LapRow, stints: &[&StintRow], position: Option<u32>) -> Lap {
    let st = stints
        .iter()
        .find(|s| s.lap_start.is_some_and(|a| a <= r.lap) && s.lap_end.is_none_or(|b| r.lap <= b));
    Lap {
        lap: r.lap,
        start: r.start,
        position,
        time_ms: r.time_ms,
        sector1_ms: r.sectors_ms[0],
        sector2_ms: r.sectors_ms[1],
        sector3_ms: r.sectors_ms[2],
        speed_trap_kph: r.speed_trap_kph,
        pit_out_lap: Some(r.pit_out),
        stint: st.map(|s| s.stint_number),
        compound: st.and_then(|s| s.compound.clone()),
        tyre_age: st.and_then(|s| Some(s.tyre_age_at_start? + r.lap - s.lap_start?)),
    }
}

fn rank(mut v: Vec<(String, String, u32)>) -> Vec<RecordEntry> {
    v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<RecordEntry> = Vec::with_capacity(v.len());
    for (i, (id, name, count)) in v.into_iter().enumerate() {
        let rank = match out.last() {
            Some(p) if p.count == count => p.rank,
            _ => i as u32 + 1,
        };
        out.push(RecordEntry {
            rank,
            id,
            name,
            count,
        });
    }
    out
}

fn round_suffix(round: Option<u8>) -> String {
    round.map(|r| format!(" round {r}")).unwrap_or_default()
}
