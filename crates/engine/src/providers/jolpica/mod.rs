//! Jolpica F1 (Ergast-compatible API): schedule, results, standings, 1950 onwards.
//! Data licence: CC BY-NC-SA 4.0 — see <https://github.com/jolpica/jolpica-f1/blob/main/TERMS.md>.

mod dto;
pub(crate) mod map;

use std::time::Duration;

use crate::fetch::{Fetcher, SourceInfo};
use crate::model::*;
use crate::{Error, Result};

pub const PROVIDER: &str = "jolpica";
pub const LICENSE: &str = "CC BY-NC-SA 4.0";
pub const DEFAULT_BASE_URL: &str = "https://api.jolpi.ca/ergast/f1/";
/// Published burst limit is 4 req/s; stay under it.
pub const MIN_INTERVAL: Duration = Duration::from_millis(350);
const PAGE: u32 = 100;

pub(crate) struct Jolpica {
    pub(crate) f: Fetcher,
}

type Sources = Vec<SourceInfo>;
/// (driver id, stop number, lap, duration in ms)
pub type PitStopRow = (String, u32, u32, Option<u64>);

impl Jolpica {
    /// Fetches every page of `path` (Jolpica caps `limit` at 100).
    fn pages(&self, path: &str, season: Option<u16>, s: &mut Sources) -> Result<Vec<dto::MrData>> {
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let key = format!("{path}.json?limit={PAGE}&offset={offset}");
            let body = self.f.get(&key, season, s)?;
            let env: dto::Envelope = serde_json::from_value(body).map_err(|e| {
                Error::provider(PROVIDER, format!("unexpected response for {path}: {e}"))
            })?;
            let total: u32 = env
                .mr_data
                .total
                .parse()
                .map_err(|_| Error::provider(PROVIDER, "unexpected MRData.total"))?;
            out.push(env.mr_data);
            offset += PAGE;
            if offset >= total {
                return Ok(out);
            }
        }
    }

    /// Races across pages, merging a race whose result rows were split by pagination.
    fn races(&self, path: &str, season: Option<u16>, s: &mut Sources) -> Result<Vec<dto::Race>> {
        let mut races: Vec<dto::Race> = Vec::new();
        for page in self.pages(path, season, s)? {
            for r in page.race_table.map(|t| t.races).unwrap_or_default() {
                match races
                    .iter_mut()
                    .find(|x| x.season == r.season && x.round == r.round)
                {
                    Some(x) => {
                        x.results.extend(r.results);
                        x.sprint_results.extend(r.sprint_results);
                        x.qualifying_results.extend(r.qualifying_results);
                        x.laps.extend(r.laps);
                        x.pit_stops.extend(r.pit_stops);
                    }
                    None => races.push(r),
                }
            }
        }
        Ok(races)
    }

    pub fn calendar(&self, season: u16, s: &mut Sources) -> Result<Calendar> {
        let events = self
            .races(&format!("{season}/races"), Some(season), s)?
            .iter()
            .map(map::event)
            .collect::<Result<_>>()?;
        Ok(Calendar { season, events })
    }

    pub fn race_results(
        &self,
        season: u16,
        round: u8,
        kind: RaceKind,
        s: &mut Sources,
    ) -> Result<Option<RaceResults>> {
        let leaf = match kind {
            RaceKind::Race => "results",
            RaceKind::Sprint => "sprint",
        };
        let races = self.races(&format!("{season}/{round}/{leaf}"), Some(season), s)?;
        races
            .first()
            .map(|r| map::race_results(r, kind))
            .transpose()
    }

    pub fn qualifying(
        &self,
        season: u16,
        round: u8,
        s: &mut Sources,
    ) -> Result<Option<QualifyingResults>> {
        let races = self.races(&format!("{season}/{round}/qualifying"), Some(season), s)?;
        races.first().map(map::qualifying).transpose()
    }

    fn standings_path(season: u16, round: Option<u8>, leaf: &str) -> String {
        match round {
            Some(r) => format!("{season}/{r}/{leaf}"),
            None => format!("{season}/{leaf}"),
        }
    }

    pub fn driver_standings(
        &self,
        season: u16,
        round: Option<u8>,
        s: &mut Sources,
    ) -> Result<Option<DriverStandings>> {
        let path = Self::standings_path(season, round, "driverstandings");
        self.driver_standings_at(&path, season, s)
    }

    /// End-of-season standings row of one driver.
    pub fn driver_season_standing(
        &self,
        season: u16,
        driver_id: &str,
        s: &mut Sources,
    ) -> Result<Option<DriverStanding>> {
        let path = format!("{season}/drivers/{driver_id}/driverstandings");
        Ok(self
            .driver_standings_at(&path, season, s)?
            .and_then(|l| l.entries.into_iter().next()))
    }

    /// End-of-season standings row of one constructor (championship from 1958).
    pub fn team_season_standing(
        &self,
        season: u16,
        team_id: &str,
        s: &mut Sources,
    ) -> Result<Option<ConstructorStanding>> {
        let path = format!("{season}/constructors/{team_id}/constructorstandings");
        Ok(self
            .constructor_standings_at(&path, season, s)?
            .and_then(|l| l.entries.into_iter().next()))
    }

    fn driver_standings_at(
        &self,
        path: &str,
        season: u16,
        s: &mut Sources,
    ) -> Result<Option<DriverStandings>> {
        let mut lists = self
            .pages(path, Some(season), s)?
            .into_iter()
            .flat_map(|p| p.standings_table.map(|t| t.lists).unwrap_or_default());
        let Some(mut first) = lists.next() else {
            return Ok(None);
        };
        for l in lists {
            first.driver_standings.extend(l.driver_standings);
        }
        map::driver_standings(&first).map(Some)
    }

    pub fn constructor_standings(
        &self,
        season: u16,
        round: Option<u8>,
        s: &mut Sources,
    ) -> Result<Option<ConstructorStandings>> {
        let path = Self::standings_path(season, round, "constructorstandings");
        self.constructor_standings_at(&path, season, s)
    }

    fn constructor_standings_at(
        &self,
        path: &str,
        season: u16,
        s: &mut Sources,
    ) -> Result<Option<ConstructorStandings>> {
        let mut lists = self
            .pages(path, Some(season), s)?
            .into_iter()
            .flat_map(|p| p.standings_table.map(|t| t.lists).unwrap_or_default());
        let Some(mut first) = lists.next() else {
            return Ok(None);
        };
        for l in lists {
            first.constructor_standings.extend(l.constructor_standings);
        }
        map::constructor_standings(&first).map(Some)
    }

    fn drivers_at(&self, path: &str, season: Option<u16>, s: &mut Sources) -> Result<Vec<Driver>> {
        self.pages(path, season, s)?
            .iter()
            .flat_map(|p| p.driver_table.iter().flat_map(|t| &t.drivers))
            .map(map::driver)
            .collect()
    }

    pub fn season_drivers(&self, season: u16, s: &mut Sources) -> Result<Vec<Driver>> {
        self.drivers_at(&format!("{season}/drivers"), Some(season), s)
    }

    pub fn team_drivers(&self, season: u16, team_id: &str, s: &mut Sources) -> Result<Vec<Driver>> {
        self.drivers_at(
            &format!("{season}/constructors/{team_id}/drivers"),
            Some(season),
            s,
        )
    }

    pub fn season_teams(&self, season: u16, s: &mut Sources) -> Result<Vec<Team>> {
        Ok(self
            .pages(&format!("{season}/constructors"), Some(season), s)?
            .iter()
            .flat_map(|p| p.constructor_table.iter().flat_map(|t| &t.constructors))
            .map(map::team)
            .collect())
    }

    pub fn circuits(&self, s: &mut Sources) -> Result<Vec<Circuit>> {
        self.pages("circuits", None, s)?
            .iter()
            .flat_map(|p| p.circuit_table.iter().flat_map(|t| &t.circuits))
            .map(map::circuit)
            .collect()
    }

    /// Number of items behind a filtered path, from one `limit=1` request.
    pub fn total(&self, path: &str, s: &mut Sources) -> Result<u32> {
        let body = self.f.get(&format!("{path}.json?limit=1"), None, s)?;
        let env: dto::Envelope = serde_json::from_value(body).map_err(|e| {
            Error::provider(PROVIDER, format!("unexpected response for {path}: {e}"))
        })?;
        env.mr_data
            .total
            .parse()
            .map_err(|_| Error::provider(PROVIDER, "unexpected MRData.total"))
    }

    /// Seasons a driver (`drivers/<id>`) or team (`constructors/<id>`) took part in.
    pub fn seasons_of(&self, subject: &str, s: &mut Sources) -> Result<Vec<u16>> {
        self.pages(&format!("{subject}/seasons"), None, s)?
            .iter()
            .flat_map(|p| p.season_table.iter().flat_map(|t| &t.seasons))
            .map(|x| {
                x.season
                    .parse()
                    .map_err(|_| Error::provider(PROVIDER, format!("bad season {:?}", x.season)))
            })
            .collect()
    }

    /// Every result row behind a results path (e.g. `results/1`, `2025/drivers/norris/results`),
    /// with its event.
    pub fn result_rows(
        &self,
        path: &str,
        season: Option<u16>,
        s: &mut Sources,
    ) -> Result<Vec<(EventRef, RaceResult)>> {
        let mut out = Vec::new();
        for r in self.races(path, season, s)? {
            let ev = map::event_ref(&r)?;
            for x in &r.results {
                out.push((ev.clone(), map::race_result(x)?));
            }
        }
        Ok(out)
    }

    /// Qualifying classifications behind a path, e.g. `2025/drivers/norris/qualifying`.
    pub fn qualifying_at(
        &self,
        path: &str,
        season: u16,
        s: &mut Sources,
    ) -> Result<Vec<QualifyingResults>> {
        self.races(path, Some(season), s)?
            .iter()
            .map(map::qualifying)
            .collect()
    }

    /// Race winners at a circuit with the driver who started from grid P1, most recent first.
    pub fn circuit_winners(&self, circuit_id: &str, s: &mut Sources) -> Result<Vec<CircuitWinner>> {
        let winners = self.result_rows(&format!("circuits/{circuit_id}/results/1"), None, s)?;
        let poles = self.result_rows(&format!("circuits/{circuit_id}/grid/1/results"), None, s)?;
        let mut out: Vec<CircuitWinner> = winners
            .into_iter()
            .map(|(event, w)| CircuitWinner {
                pole_start: poles
                    .iter()
                    .find(|(e, _)| (e.season, e.round) == (event.season, event.round))
                    .map(|(_, p)| p.driver.clone()),
                grid: w.grid,
                event,
                driver: w.driver,
                team: w.team,
            })
            .collect();
        out.sort_by_key(|w| std::cmp::Reverse((w.event.season, w.event.round)));
        Ok(out)
    }

    /// Lap-by-lap position and time of one driver (provider coverage: 1996 onwards).
    pub fn laps(
        &self,
        season: u16,
        round: u8,
        driver_id: &str,
        s: &mut Sources,
    ) -> Result<Vec<Lap>> {
        let races = self.races(
            &format!("{season}/{round}/drivers/{driver_id}/laps"),
            Some(season),
            s,
        )?;
        let mut out = Vec::new();
        for l in races.iter().flat_map(|r| &r.laps) {
            for t in l.timings.iter().filter(|t| t.driver_id == driver_id) {
                out.push(Lap {
                    lap: map::num("lap", &l.number)?,
                    position: map::opt_num("position", t.position.as_ref())?,
                    time_ms: t.time.as_deref().and_then(map::lap_time_ms),
                });
            }
        }
        Ok(out)
    }

    /// Pit stops of a race as (driver id, stop) rows (provider coverage: 2011 onwards).
    pub fn pit_stops(&self, season: u16, round: u8, s: &mut Sources) -> Result<Vec<PitStopRow>> {
        let races = self.races(&format!("{season}/{round}/pitstops"), Some(season), s)?;
        races
            .iter()
            .flat_map(|r| &r.pit_stops)
            .map(|p| {
                Ok((
                    p.driver_id.clone(),
                    map::num("stop", &p.stop)?,
                    map::num("lap", &p.lap)?,
                    p.duration.as_deref().and_then(map::lap_time_ms),
                ))
            })
            .collect()
    }
}
