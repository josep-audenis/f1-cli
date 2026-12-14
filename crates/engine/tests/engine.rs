//! Engine behaviour against recorded fixtures (offline) and a local mock server.
//! No test touches the real network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use f1_cli_engine::model::{Outcome, RaceKind, SessionKind};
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
