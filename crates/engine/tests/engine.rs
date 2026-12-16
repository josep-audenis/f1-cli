//! Engine behaviour against recorded fixtures (offline) and a local mock server.
//! No test touches the real network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use f1_cli_engine::cache::{Cache, Entry};
use f1_cli_engine::model::{Lap, Outcome, RaceKind, RecordKind, SafetyCars, SessionKind};
use f1_cli_engine::{Engine, EngineConfig, Error, EventSel, NetworkMode, SeasonSel};

const NOW: &str = "2026-12-14T12:00:00Z";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn offline() -> Engine {
    let mut cfg = EngineConfig::new(fixtures(), "f1cli-test");
    cfg.network = NetworkMode::Offline;
    cfg.now = Some(NOW.parse().unwrap());
    Engine::new(cfg).unwrap()
}

fn tmp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("f1-cli-engine-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Serves canned responses in order and counts requests.
fn serve(responses: Vec<String>) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(0));
    let hits2 = hits.clone();
    std::thread::spawn(move || {
        for resp in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            *hits2.lock().unwrap() += 1;
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (url, hits)
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn fixture_body(rel: &str) -> String {
    let raw = std::fs::read_to_string(fixtures().join(rel)).unwrap();
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    v["body"].to_string()
}

const CAL_2025: &str = "v1/jolpica/2025/races.limit=100.offset=0.json";

// ---- mapping, against recorded data ----

#[test]
fn calendar_marks_sprint_weekends_and_orders_sessions() {
    let cal = offline().calendar(SeasonSel::Year(2025)).unwrap().data;
    assert_eq!(cal.events.len(), 24);
    let china = &cal.events[1];
    assert!(china.sprint_weekend);
    let kinds: Vec<_> = china.sessions.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [
            SessionKind::Fp1,
            SessionKind::SprintQualifying,
            SessionKind::Sprint,
            SessionKind::Qualifying,
            SessionKind::Race
        ]
    );
    assert!(!cal.events[0].sprint_weekend);
}

#[test]
fn early_era_event_has_dates_but_no_times() {
    let r = offline()
        .race_results(SeasonSel::Year(1955), &EventSel::Round(1), RaceKind::Race)
        .unwrap();
    assert!(r.data.entries[0].driver.code.is_none());
    let cal = offline().calendar(SeasonSel::Year(1955)).unwrap().data;
    assert!(cal.events.iter().all(|e| e.start.is_none()));
}

#[test]
fn sprint_weekend_with_disqualifications() {
    let e = offline();
    let sprint = e
        .race_results(
            SeasonSel::Year(2025),
            &"china".parse().unwrap(),
            RaceKind::Sprint,
        )
        .unwrap()
        .data;
    assert_eq!((sprint.event.round, sprint.kind), (2, RaceKind::Sprint));
    assert_eq!(sprint.entries[0].driver.id, "hamilton");
    let r = e
        .race_results(
            SeasonSel::Year(2025),
            &"china".parse().unwrap(),
            RaceKind::Race,
        )
        .unwrap()
        .data;
    let dsq: Vec<_> = r
        .entries
        .iter()
        .filter(|e| e.outcome == Outcome::Disqualified)
        .collect();
    assert!(!dsq.is_empty());
    assert!(dsq.iter().all(|e| e.points == 0.0));
}

#[test]
fn race_results_parse_times_and_fastest_lap() {
    let r = offline()
        .race_results(
            SeasonSel::Year(2010),
            &"monaco".parse().unwrap(),
            RaceKind::Race,
        )
        .unwrap();
    let w = &r.data.entries[0];
    assert_eq!(w.driver.id, "webber");
    assert_eq!(w.grid, Some(1));
    assert!(w.time_ms.is_some());
    assert!(
        r.data
            .entries
            .iter()
            .any(|e| e.fastest_lap.as_ref().is_some_and(|f| f.rank == Some(1)))
    );
    assert!(r.data.entries.iter().any(|e| e.outcome == Outcome::Retired));
    // provenance: every document came from the cache
    assert!(!r.sources.is_empty() && r.sources.iter().all(|s| s.from_cache));
}

#[test]
fn defaults_resolve_to_latest_completed_and_are_reported() {
    let st = offline()
        .driver_standings(SeasonSel::Default, None)
        .unwrap();
    assert_eq!(st.data.season, 2026);
    let season = st.resolved.iter().find(|r| r.field == "season").unwrap();
    assert_eq!(season.value, "2026");
    assert_eq!(season.how, f1_cli_engine::How::Default);
}

#[test]
fn ambiguous_selector_is_an_error_with_candidates() {
    match offline().race_results(
        SeasonSel::Year(2025),
        &"usa".parse().unwrap(),
        RaceKind::Race,
    ) {
        Err(Error::Ambiguous { candidates, .. }) => assert_eq!(candidates.len(), 3),
        other => panic!("{other:?}"),
    }
}

#[test]
fn driver_team_circuit_profiles() {
    let e = offline();
    let d = e.driver("NOR", SeasonSel::Year(2025)).unwrap().data;
    assert_eq!((d.driver.id.as_str(), d.position), ("norris", Some(1)));
    let t = e.team("ferrari", SeasonSel::Year(2025)).unwrap().data;
    assert!(t.drivers.iter().any(|d| d.id == "hamilton"));
    let c = e.circuit("monaco").unwrap().data;
    assert!(
        c.winners
            .windows(2)
            .all(|w| w[0].event.season >= w[1].event.season)
    );
}

#[test]
fn sprint_qualifying_from_openf1_mapped_to_canonical_ids() {
    let e = offline();
    let q = e
        .sprint_qualifying(SeasonSel::Year(2025), &"china".parse().unwrap())
        .unwrap();
    assert_eq!(q.data.session, SessionKind::SprintQualifying);
    let p1 = &q.data.entries[0];
    assert_eq!(
        (p1.position, p1.driver.id.as_str(), p1.team.id.as_str()),
        (Some(1), "hamilton", "ferrari")
    );
    assert_eq!(p1.q3_ms, Some(90_849));
    // eliminated in SQ1: no SQ2/SQ3 time
    assert!(
        q.data
            .entries
            .iter()
            .any(|x| x.q1_ms.is_some() && x.q2_ms.is_none())
    );
    let providers: Vec<_> = q.sources.iter().map(|s| s.provider.as_str()).collect();
    assert!(providers.contains(&"openf1") && providers.contains(&"jolpica"));
    // 2023 "Sprint Shootout" counts as sprint qualifying
    let baku = e
        .sprint_qualifying(SeasonSel::Year(2023), &"baku".parse().unwrap())
        .unwrap();
    assert_eq!(baku.data.entries[0].driver.id, "leclerc");
}

#[test]
fn sprint_qualifying_not_available_without_the_session() {
    let e = offline();
    for (y, ev) in [(2021, "silverstone"), (2025, "monaco")] {
        assert!(matches!(
            e.sprint_qualifying(SeasonSel::Year(y), &ev.parse().unwrap()),
            Err(Error::NotAvailable(_))
        ));
    }
}

#[test]
fn next_event_is_none_when_no_calendar_is_published() {
    assert!(offline().next_event().unwrap().data.is_none());
}

#[test]
fn unrun_or_missing_data_is_not_available() {
    let e = offline();
    assert!(matches!(
        e.race_results(
            SeasonSel::Year(2025),
            &EventSel::Round(24),
            RaceKind::Sprint
        ),
        Err(Error::NotAvailable(_))
    ));
    assert!(matches!(
        e.constructor_standings(SeasonSel::Year(1955), None),
        Err(Error::NotAvailable(_))
    ));
}

// ---- network modes, against a mock server ----

fn online(dir: &Path, url: &str) -> Engine {
    let mut cfg = EngineConfig::new(dir.to_path_buf(), "f1cli-test");
    cfg.jolpica_base_url = url.to_owned();
    Engine::new(cfg).unwrap()
}

#[test]
fn second_call_within_freshness_makes_no_request() {
    let dir = tmp_dir("fresh");
    let (url, hits) = serve(vec![http("200 OK", &fixture_body(CAL_2025))]);
    let e = online(&dir, &url);
    let first = e.calendar(SeasonSel::Year(2025)).unwrap();
    assert!(!first.sources[0].from_cache);
    let second = e.calendar(SeasonSel::Year(2025)).unwrap();
    assert!(second.sources[0].from_cache);
    assert_eq!(*hits.lock().unwrap(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn provider_failure_serves_stale_cache() {
    let dir = tmp_dir("stale");
    // seed an old entry
    let raw = std::fs::read_to_string(fixtures().join(CAL_2025)).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    v["fetched_at"] = "2020-01-01T00:00:00Z".into();
    let path = dir.join(CAL_2025);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, v.to_string()).unwrap();

    let (url, hits) = serve(vec![http("503 Service Unavailable", ""); 3]);
    let r = online(&dir, &url).calendar(SeasonSel::Year(2025)).unwrap();
    assert!(r.sources[0].stale && r.sources[0].from_cache);
    assert_eq!(r.data.events.len(), 24);
    assert_eq!(*hits.lock().unwrap(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_miss_is_reported() {
    let dir = tmp_dir("miss");
    let mut cfg = EngineConfig::new(dir.clone(), "f1cli-test");
    cfg.network = NetworkMode::Offline;
    let err = Engine::new(cfg)
        .unwrap()
        .calendar(SeasonSel::Year(2025))
        .unwrap_err();
    assert!(matches!(err, Error::OfflineMiss { .. }));
}

// ---- Phase 1.5: history, careers, head-to-head, records, laps, pit stops, download ----

#[test]
fn circuit_history_has_winner_grid_and_p1_starter() {
    let c = offline().circuit("monaco").unwrap().data;
    let w = c.winners.iter().find(|w| w.event.season == 2025).unwrap();
    assert_eq!((w.driver.id.as_str(), w.grid), ("norris", Some(1)));
    assert_eq!(w.pole_start.as_ref().unwrap().id, "norris");
}

#[test]
fn careers_from_season_standings_and_totals() {
    let e = offline();
    let p = e
        .driver_career("piastri", SeasonSel::Year(2025))
        .unwrap()
        .data;
    let years: Vec<u16> = p.seasons.iter().map(|s| s.season).collect();
    assert_eq!(years, [2023, 2024, 2025, 2026]);
    assert_eq!(
        (p.totals.seasons, p.totals.titles, p.totals.wins),
        (4, 0, 9)
    );
    assert_eq!(p.seasons[2].position, Some(3));
    assert_eq!(p.seasons[2].teams[0].id, "mclaren");

    let h = e.team_career("haas", SeasonSel::Year(2025)).unwrap().data;
    assert_eq!((h.totals.seasons, h.totals.wins), (11, 0));
    assert!(
        h.seasons
            .iter()
            .all(|s| s.teams.is_empty() && s.position.is_some())
    );
}

#[test]
fn compare_counts_head_to_head() {
    let e = offline();
    let c = e.compare("NOR", "PIA", SeasonSel::Year(2025)).unwrap().data;
    assert_eq!(
        (c.a.driver.id.as_str(), c.b.driver.id.as_str()),
        ("norris", "piastri")
    );
    assert_eq!((c.a.wins, c.b.wins), (7, 7));
    assert_eq!((c.a.races_ahead, c.b.races_ahead), (14, 10));
    assert_eq!((c.a.qualifying_ahead, c.b.qualifying_ahead), (13, 11));
    assert_eq!((c.a.position, c.b.position), (Some(1), Some(3)));
    assert_eq!(c.races.len(), 24);
    assert!(matches!(
        e.compare("NOR", "norris", SeasonSel::Year(2025)),
        Err(Error::Usage(_))
    ));
}

#[test]
fn laps_and_pit_stops() {
    let e = offline();
    let l = e
        .laps(
            "webber",
            SeasonSel::Year(2010),
            &"monaco".parse().unwrap(),
            None,
        )
        .unwrap()
        .data;
    assert_eq!(l.laps.len(), 78);
    assert_eq!(l.laps[0], Lap::basic(1, Some(1), Some(86_841)));
    let p = e
        .pit_stops(SeasonSel::Year(2025), &"monza".parse().unwrap())
        .unwrap()
        .data;
    let first = &p.entries[0];
    assert_eq!(
        (first.driver.id.as_str(), first.lap, first.duration_ms),
        ("lawson", 9, Some(24_156))
    );
    // outside provider coverage: no request is made (these are not in the fixtures)
    assert!(matches!(
        e.pit_stops(SeasonSel::Year(2010), &"monaco".parse().unwrap()),
        Err(Error::NotAvailable(_))
    ));
    assert!(matches!(
        e.laps("fangio", SeasonSel::Year(1955), &"1".parse().unwrap(), None),
        Err(Error::NotAvailable(_))
    ));
}

#[test]
fn season_download_reports_progress_and_reuses_the_cache() {
    let mut calls = Vec::new();
    let d = offline()
        .download_season(SeasonSel::Year(1950), &mut |done, total| {
            calls.push((done, total))
        })
        .unwrap()
        .data;
    // calendar + drivers' standings (no constructors' title before 1958) + 7 × (results, qualifying)
    assert_eq!((d.rounds, d.requests, d.fetched), (7, 16, 0));
    assert_eq!(calls.len(), 15);
    assert_eq!(calls.last(), Some(&(15, 15)));
}

#[test]
fn records_rank_ties_and_keep_them_at_the_cut() {
    // Obviously fake data: only the counting and ranking are under test.
    let dir = tmp_dir("records");
    let row = |id: &str| {
        serde_json::json!({"position": "1", "positionText": "1", "points": "0",
            "Driver": {"driverId": id, "givenName": "Test", "familyName": id},
            "Constructor": {"constructorId": "fake_team", "name": "Fake Team"}})
    };
    let race = |round: u32, id: &str| {
        serde_json::json!({"season": "2999", "round": round.to_string(), "raceName": "Fake Grand Prix",
            "Circuit": {"circuitId": "fake", "circuitName": "Fake",
                "Location": {"locality": "Nowhere", "country": "Nowhere"}},
            "date": "2999-01-01", "Results": [row(id)]})
    };
    let body = serde_json::json!({"MRData": {"total": "4", "RaceTable": {"Races": [
        race(1, "fake_a"), race(2, "fake_a"), race(3, "fake_c"), race(4, "fake_b")]}}});
    Cache::new(&dir)
        .put(
            "jolpica",
            "results/1.json?limit=100&offset=0",
            &Entry {
                url: "fake".into(),
                fetched_at: NOW.parse().unwrap(),
                body,
            },
        )
        .unwrap();
    let mut cfg = EngineConfig::new(dir.clone(), "f1cli-test");
    cfg.network = NetworkMode::Offline;
    cfg.now = Some(NOW.parse().unwrap());
    let e = Engine::new(cfg).unwrap();

    let r = e.records(RecordKind::Wins, false, Some(2)).unwrap().data;
    let got: Vec<_> = r
        .entries
        .iter()
        .map(|x| (x.rank, x.id.as_str(), x.count))
        .collect();
    assert_eq!(got, [(1, "fake_a", 2), (2, "fake_b", 1), (2, "fake_c", 1)]);
    let one = e.records(RecordKind::Wins, false, Some(1)).unwrap().data;
    assert_eq!(one.entries.len(), 1);
    let teams = e.records(RecordKind::Wins, true, None).unwrap().data;
    assert_eq!((teams.entries.len(), teams.entries[0].count), (1, 4));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Phase 2 (first slice): OpenF1 session data and pace ----

#[test]
fn openf1_laps_carry_sectors_tyres_and_race_positions() {
    let e = offline();
    let monza = "monza".parse().unwrap();
    let race = e
        .laps("NOR", SeasonSel::Year(2025), &monza, None)
        .unwrap()
        .data;
    assert_eq!(race.session, SessionKind::Race);
    let l1 = &race.laps[0];
    assert_eq!(
        (l1.lap, l1.position, l1.time_ms),
        (1, Some(2), Some(87_923))
    );
    assert_eq!(
        (l1.sector1_ms, l1.compound.as_deref(), l1.tyre_age),
        (Some(30_109), Some("MEDIUM"), Some(0))
    );

    let q = e
        .laps(
            "NOR",
            SeasonSel::Year(2025),
            &monza,
            Some(SessionKind::Qualifying),
        )
        .unwrap()
        .data;
    assert_eq!(q.laps[0].pit_out_lap, Some(true));
    assert_eq!(
        (q.laps[1].time_ms, q.laps[1].position),
        (Some(79_611), None)
    );

    // practice laps before 2023 are outside every provider's coverage
    assert!(matches!(
        e.laps(
            "webber",
            SeasonSel::Year(2010),
            &"monaco".parse().unwrap(),
            Some(SessionKind::Fp1)
        ),
        Err(Error::NotAvailable(_))
    ));
}

#[test]
fn session_streams_from_openf1() {
    let e = offline();
    let monza = "monza".parse().unwrap();
    let st = e.stints(SeasonSel::Year(2025), &monza, None).unwrap().data;
    let nor: Vec<_> = st.entries.iter().filter(|s| s.car_number == 4).collect();
    assert_eq!(nor.len(), 2);
    assert_eq!(nor[1].compound.as_deref(), Some("SOFT"));
    assert_eq!(nor[0].driver.as_ref().unwrap().id, "norris");

    let w = e.weather(SeasonSel::Year(2025), &monza, None).unwrap().data;
    assert_eq!(w.samples.len(), 144);
    assert!(w.samples.windows(2).all(|p| p[0].time <= p[1].time));

    let rc = e
        .race_control(SeasonSel::Year(2025), &monza, None)
        .unwrap()
        .data;
    assert_eq!(rc.messages[0].flag.as_deref(), Some("GREEN"));

    assert!(matches!(
        e.weather(SeasonSel::Year(2021), &"silverstone".parse().unwrap(), None),
        Err(Error::NotAvailable(_))
    ));
}

#[test]
fn pace_compares_clean_laps_with_method_notes() {
    let e = offline();
    let drivers = ["NOR".to_owned(), "PIA".to_owned()];
    let p = e
        .pace(
            &drivers,
            SeasonSel::Year(2025),
            &"monza".parse().unwrap(),
            None,
        )
        .unwrap()
        .data;
    let (a, b) = (&p.drivers[0], &p.drivers[1]);
    assert_eq!(
        (a.driver.id.as_str(), a.laps_total, a.laps_clean),
        ("norris", 53, 50)
    );
    assert_eq!(b.laps_clean, 50);
    assert_eq!(p.median_delta_ms, Some(28));
    assert_eq!(a.stints.len(), 2);
    assert!(a.stints[0].slope_stderr_ms.is_some());
    assert!(p.method.iter().any(|m| m.contains("not fuel-corrected")));

    let twice = ["NOR".to_owned(), "norris".to_owned()];
    assert!(matches!(
        e.pace(
            &twice,
            SeasonSel::Year(2025),
            &"monza".parse().unwrap(),
            None
        ),
        Err(Error::Usage(_))
    ));
}

#[test]
fn telemetry_of_fastest_lap_with_delta_at_the_line() {
    let e = offline();
    let monza = "monza".parse().unwrap();
    let t = e
        .telemetry(
            "NOR",
            SeasonSel::Year(2025),
            &monza,
            None,
            None,
            Some("PIA"),
        )
        .unwrap()
        .data;
    assert_eq!((t.lap.lap, t.lap.lap_time_ms), (53, Some(80_901)));
    let vs = t.vs.as_ref().unwrap();
    assert_eq!(
        (vs.driver.id.as_str(), vs.lap, vs.lap_time_ms),
        ("piastri", 47, Some(81_245))
    );
    let s = &t.lap.samples;
    assert_eq!(s.len(), 294);
    assert!(s.windows(2).all(|w| w[0].distance_m <= w[1].distance_m));
    // Distance integrates to roughly a lap of Monza (5.79 km).
    assert!((5_600.0..5_900.0).contains(&s.last().unwrap().distance_m));
    // Distances are scaled to a common length, so the delta at the line is the lap-time gap.
    let last = s.iter().rev().find_map(|x| x.delta_ms).unwrap();
    assert!((last - 344).abs() <= 5, "{last}");
    assert!(vs.samples.iter().all(|x| x.delta_ms.is_none()));

    assert!(matches!(
        e.telemetry("NOR", SeasonSel::Year(2025), &monza, None, Some(99), None),
        Err(Error::NotAvailable(_))
    ));
    assert!(matches!(
        e.telemetry(
            "NOR",
            SeasonSel::Year(2025),
            &monza,
            None,
            None,
            Some("norris")
        ),
        Err(Error::Usage(_))
    ));
}

#[test]
fn sectors_and_delta() {
    let e = offline();
    let monza = "monza".parse().unwrap();
    let s = e
        .sectors(
            &["NOR".into(), "PIA".into()],
            SeasonSel::Year(2025),
            &monza,
            None,
        )
        .unwrap()
        .data;
    let nor = &s.drivers[0];
    assert_eq!((nor.best_lap, nor.best_lap_ms), (Some(53), Some(80_901)));
    let parts = [nor.sector1, nor.sector2, nor.sector3].map(|x| x.unwrap().ms);
    assert_eq!(nor.ideal_lap_ms, Some(parts.iter().sum()));
    assert!(nor.ideal_lap_ms <= nor.best_lap_ms);
    let d = s.delta.unwrap();
    assert_eq!(d.best_lap_ms, Some(80_901 - 81_245));
    assert!(!s.method.is_empty());
}

#[test]
fn overtakes_with_tally_and_driver_filter() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let o = e
        .overtakes(SeasonSel::Year(2025), &monza, None, None)
        .unwrap()
        .data;
    let n = o.overtakes.len() as u32;
    assert!(n > 0);
    // Every overtake has one maker and one loser.
    assert_eq!(o.by_driver.iter().map(|t| t.made).sum::<u32>(), n);
    assert_eq!(o.by_driver.iter().map(|t| t.lost).sum::<u32>(), n);
    assert!(o.by_driver.windows(2).all(|w| w[0].made >= w[1].made));
    assert!(o.overtakes.windows(2).all(|w| w[0].time <= w[1].time));

    let lec = e
        .overtakes(SeasonSel::Year(2025), &monza, None, Some("LEC"))
        .unwrap()
        .data;
    assert_eq!(lec.by_driver.len(), 1);
    let t = &lec.by_driver[0];
    assert_eq!(t.driver.as_ref().unwrap().id, "leclerc");
    assert_eq!(t.made + t.lost, lec.overtakes.len() as u32);

    assert!(matches!(
        e.overtakes(
            SeasonSel::Year(2025),
            &monza,
            Some(SessionKind::Qualifying),
            None
        ),
        Err(Error::Usage(_))
    ));
}

#[test]
fn gaps_at_lap_end_agree_with_positions() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let g = e
        .gaps(
            &["NOR".into(), "PIA".into()],
            SeasonSel::Year(2025),
            &monza,
            None,
        )
        .unwrap()
        .data;
    let nor = &g.drivers[0];
    assert_eq!(nor.driver.id, "norris");
    let last = nor.laps.last().unwrap();
    assert_eq!((last.lap, last.position), (53, Some(2)));
    assert_eq!(last.gap_to_leader_ms, Some(19_207));
    // Two sources agree: whenever Jolpica has a driver leading, OpenF1's gap is zero.
    for d in &g.drivers {
        for l in &d.laps {
            assert!(
                l.gap_to_leader_ms.is_some(),
                "{} lap {}",
                d.driver.id,
                l.lap
            );
            if l.position == Some(1) {
                assert_eq!(l.gap_to_leader_ms, Some(0), "lap {}", l.lap);
            }
        }
    }
    assert!(!g.method.is_empty());
    assert!(matches!(
        e.gaps(
            &["NOR".into()],
            SeasonSel::Year(2025),
            &monza,
            Some(SessionKind::Qualifying)
        ),
        Err(Error::Usage(_))
    ));
}

#[test]
fn replay_frames_follow_the_race() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let r = e.replay(SeasonSel::Year(2025), &monza, None).unwrap().data;
    assert_eq!(r.total_laps(), 53);
    let code = |c: &f1_cli_engine::model::ReplayCar| {
        c.driver
            .as_ref()
            .and_then(|d| d.code.clone())
            .unwrap_or_default()
    };

    let f = r.frame(r.time_after_lap(20).unwrap(), true);
    assert_eq!((f.lap, f.cars.len()), (21, 20));
    assert_eq!(code(&f.cars[0]), "VER");
    assert_eq!(f.cars[0].gap_to_leader_ms, Some(0));
    // Cars on the lead lap have completed lap 20; HUL did not start.
    assert!(
        f.cars
            .iter()
            .filter(|c| c.laps_completed > 0)
            .all(|c| c.laps_completed >= 19)
    );
    let hul = f.cars.iter().find(|c| code(c) == "HUL").unwrap();
    assert_eq!((hul.laps_completed, hul.gap_to_leader_ms), (0, None));
    assert!(!f.method.is_empty());

    // Map: the outline is one lap, and every running car (19; HUL did not start) is
    // placed inside its bounding box.
    let track = r.track.as_ref().unwrap();
    assert!(track.points.len() > 200);
    let (xs, ys): (Vec<f64>, Vec<f64>) = track.points.iter().map(|p| (p.1, p.2)).unzip();
    let within = |v: f64, a: &[f64]| {
        a.iter().cloned().fold(f64::MAX, f64::min) <= v
            && v <= a.iter().cloned().fold(f64::MIN, f64::max)
    };
    let at = r.car_positions(r.time_after_lap(20).unwrap());
    assert_eq!(at.len(), 19);
    assert!(at.iter().all(|&(_, x, y)| within(x, &xs) && within(y, &ys)));

    let f = r.frame(r.end().unwrap(), false);
    let top: Vec<_> = f.cars.iter().take(3).map(code).collect();
    assert_eq!(top, ["VER", "NOR", "PIA"]);
    // Official margin 19.207 s; lap-start timing is good to about 0.2 s.
    let gap = f.cars[1].gap_to_leader_ms.unwrap() as i64;
    assert!((gap - 19_207).abs() < 300, "{gap}");

    assert!(matches!(
        e.replay(SeasonSel::Year(2025), &monza, Some(SessionKind::Qualifying)),
        Err(Error::Usage(_))
    ));
}

#[test]
fn simulate_explains_the_actual_race() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let run = |pit: &[u32], c: Option<&[String]>, seed| {
        e.simulate(
            SeasonSel::Year(2025),
            &monza,
            None,
            "NOR",
            pit,
            c,
            500,
            seed,
            SafetyCars::Random,
        )
    };
    let s = run(&[40], None, 1).unwrap().data;
    assert_eq!(s.laps, 53);
    assert_eq!(s.strategies[0].pit_laps, [46]);
    assert_eq!(s.strategies[0].compounds, ["MEDIUM", "SOFT"]);
    assert_eq!(s.strategies[1].compounds, ["MEDIUM", "SOFT"]);
    // Fuel and wear separate: fuel burn makes laps faster, tyre age slower.
    assert!(s.model.fuel_ms_per_lap < -30.0 && s.model.fuel_ms_per_lap > -100.0);
    let hard = s
        .model
        .compounds
        .iter()
        .find(|c| c.compound == "HARD")
        .unwrap();
    assert!(hard.wear_ms_per_lap > 0.0 && hard.wear_stderr_ms < 10.0);
    assert!(s.model.pit_loss_ms > 15_000.0 && s.model.pit_loss_ms < 35_000.0);
    // In-sample check: the real time falls inside the simulated spread of the real
    // strategy (Monza 2025 had no safety car).
    let (actual, t) = (s.actual_ms.unwrap(), s.strategies[0].time);
    assert!(t.p10 <= actual && actual <= t.p90, "{actual} not in {t:?}");
    // Seeded.
    assert_eq!(run(&[40], None, 1).unwrap().data, s);
    assert_ne!(run(&[40], None, 2).unwrap().data.delta, s.delta);
    // Letters for compounds; a two-stop costs an extra stop.
    let c: Vec<String> = ["m", "h", "h"].map(String::from).to_vec();
    let two = run(&[20, 35], Some(&c), 1).unwrap().data;
    assert_eq!(two.strategies[1].compounds, ["MEDIUM", "HARD", "HARD"]);
    assert!(two.delta.p50 > 5_000);
    // Errors.
    assert!(matches!(run(&[20, 30], None, 1), Err(Error::Usage(_))));
    assert!(matches!(run(&[60], None, 1), Err(Error::Usage(_))));
    let wet: Vec<String> = ["medium", "wet"].map(String::from).to_vec();
    assert!(matches!(
        run(&[20], Some(&wet), 1),
        Err(Error::NotAvailable(_))
    ));
}

#[test]
fn optimize_finds_strategies_against_the_actual_one() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let run = |driver, seed| {
        e.optimize_strategy(
            SeasonSel::Year(2025),
            &monza,
            None,
            driver,
            300,
            seed,
            SafetyCars::Random,
        )
    };
    let o = run("NOR", 1).unwrap().data;
    assert_eq!(o.laps, 53);
    assert_eq!(o.actual.pit_laps, [46]);
    assert!(o.screened > 1000);
    assert_eq!(o.candidates.len(), 10);
    let mut seen = Vec::new();
    for c in &o.candidates {
        // Rules and search bounds: start tyre kept, two dry compounds, 5-lap stints.
        assert_eq!(c.compounds[0], "MEDIUM");
        assert!(c.compounds.iter().any(|x| x != "MEDIUM"));
        assert!(c.pit_laps.len() <= 2);
        let mut b = vec![0];
        b.extend(&c.pit_laps);
        b.push(53);
        assert!(b.windows(2).all(|w| w[1] - w[0] >= 5));
        assert!(c.delta.p10 <= c.delta.p50 && c.delta.p50 <= c.delta.p90);
        // One candidate per tyre sequence.
        assert!(!seen.contains(&c.compounds));
        seen.push(c.compounds.clone());
    }
    assert!(
        o.candidates
            .windows(2)
            .all(|w| w[0].delta.p50 <= w[1].delta.p50)
    );
    // The best is at least as fast as what the driver ran.
    assert!(o.candidates[0].delta.p50 <= 0);
    assert_eq!(run("NOR", 1).unwrap().data, o);
    // Safety cars: drawn by default (they slow the field, so the slow end of the times
    // moves out), off on request.
    let sc = o.model.safety_cars.as_ref().unwrap();
    let chance = sc.race_sc_chance.unwrap();
    assert!(chance > 0.3 && chance < 0.6);
    assert!(sc.actual.is_empty());
    assert_eq!((sc.sc_react_laps, sc.vsc_react_laps), (Some(16), Some(4)));
    let mode = |m| {
        e.optimize_strategy(SeasonSel::Year(2025), &monza, None, "NOR", 300, 1, m)
            .unwrap()
            .data
    };
    let green = mode(SafetyCars::Off);
    assert!(green.model.safety_cars.is_none());
    assert!(o.actual.time.p90 > green.actual.time.p90 + 60_000);
    // Monza 2025 had no safety car: replaying the race's own runs every lap under green.
    let actual = mode(SafetyCars::Actual);
    let sc = actual.model.safety_cars.as_ref().unwrap();
    assert_eq!(sc.mode, SafetyCars::Actual);
    assert!(sc.actual.is_empty() && sc.race_sc_chance.is_none());
    assert!(sc.sc_react_laps.is_none());
    assert_eq!(actual.candidates, green.candidates);
    assert!(matches!(
        e.optimize_strategy(
            SeasonSel::Year(2025),
            &monza,
            None,
            "NOR",
            0,
            1,
            SafetyCars::Random
        ),
        Err(Error::Usage(_))
    ));
}

#[test]
fn backtest_holds_out_the_end_of_the_race() {
    let e = offline();
    let monza: EventSel = "monza".parse().unwrap();
    let run = |share, seed| e.backtest(SeasonSel::Year(2025), &monza, None, share, 200, seed);
    let b = run(0.6, 1).unwrap().data;
    assert_eq!((b.laps, b.fit_laps), (53, 32));
    assert_eq!(b.laps_predicted, 21);
    assert_eq!(b.summary.drivers as usize, b.drivers.len());
    assert!(b.drivers.len() >= 10);
    // Lapped and retired cars are skipped with a reason, not silently dropped.
    assert!(
        b.skipped
            .iter()
            .any(|s| s.contains("did not run every lap"))
    );
    for d in &b.drivers {
        assert!(d.predicted.p10 <= d.predicted.p50 && d.predicted.p50 <= d.predicted.p90);
        assert_eq!(d.error_ms, d.actual_ms as i64 - d.predicted.p50 as i64);
    }
    // Sanity bound, not a quality target: errors over 21 laps stay within a minute.
    assert!(b.summary.median_abs_error_ms < 60_000);
    assert_eq!(run(0.6, 1).unwrap().data, b);
    assert!(matches!(run(0.05, 1), Err(Error::Usage(_))));
    assert!(matches!(run(1.5, 1), Err(Error::Usage(_))));
}
