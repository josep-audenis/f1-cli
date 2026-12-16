//! One function per data command: engine call → Report (JSON envelope + table/CSV sections).

use anyhow::Result;
use f1_cli_engine::model::*;
use f1_cli_engine::{Engine, EventSel, SeasonSel};

use crate::output::{
    Report, SPARK_WIDTH, Section, col, csv_only, duration_ms, local_time, num, opt, points,
    sparklines,
};

pub fn event_sel(e: &Option<String>) -> EventSel {
    e.as_deref()
        .unwrap_or("last")
        .parse()
        .unwrap_or(EventSel::Last)
}

fn session_time(s: &Session) -> String {
    match s.start {
        Some(t) => local_time(t),
        None => format!("{} (time TBC)", s.date),
    }
}

fn driver_name(d: &Driver) -> String {
    d.full_name()
}

fn teams(ts: &[Team]) -> String {
    ts.iter()
        .map(|t| t.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

pub fn calendar(e: &Engine, season: SeasonSel) -> Result<Report> {
    let (mut r, cal) = Report::new("calendar", e.calendar(season)?, e.now())?;
    let next = cal
        .events
        .iter()
        .find(|ev| !e.event_completed(ev))
        .map(|ev| ev.round);
    let rows = cal
        .events
        .iter()
        .map(|ev| {
            let status = if e.event_completed(ev) {
                "done"
            } else if Some(ev.round) == next {
                "next"
            } else {
                ""
            };
            vec![
                ev.round.to_string(),
                ev.name.clone(),
                ev.circuit.id.clone(),
                format!("{}, {}", ev.circuit.locality, ev.circuit.country),
                ev.date.to_string(),
                if ev.sprint_weekend {
                    "yes".into()
                } else {
                    String::new()
                },
                status.into(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} season · {} rounds",
            cal.season,
            cal.events.len()
        )),
        vec![
            num("round", "Rd"),
            col("name", "Grand Prix"),
            col("circuit_id", "Circuit"),
            col("location", "Location"),
            col("date", "Race date"),
            col("sprint", "Sprint"),
            col("status", "Status"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn next(e: &Engine) -> Result<Report> {
    let (mut r, ev) = Report::new("next", e.next_event()?, e.now())?;
    match ev {
        None => r.sections.push(Section::kv(
            Some("No upcoming event is published yet.".into()),
            vec![],
        )),
        Some(ev) => {
            let rows = ev
                .sessions
                .iter()
                .map(|s| {
                    vec![
                        s.kind.label().to_owned(),
                        session_time(s),
                        s.start.map(|t| countdown(e.now(), t)).unwrap_or_default(),
                    ]
                })
                .collect();
            r.sections.push(Section::table(
                Some(format!(
                    "{} · Round {} · {}\n{}, {}, {}",
                    ev.season,
                    ev.round,
                    ev.name,
                    ev.circuit.name,
                    ev.circuit.locality,
                    ev.circuit.country
                )),
                vec![
                    col("session", "Session"),
                    col("start", "Starts (local time)"),
                    col("in", "In"),
                ],
                rows,
            ));
            r.csv = Some(0);
        }
    }
    Ok(r)
}

fn countdown(now: jiff::Timestamp, t: jiff::Timestamp) -> String {
    let secs = t.duration_since(now).as_secs();
    if secs <= 0 {
        return "started".into();
    }
    let (d, h, m) = (secs / 86_400, secs / 3600 % 24, secs / 60 % 60);
    match d {
        0 => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

pub fn standings(
    e: &Engine,
    constructors: bool,
    season: SeasonSel,
    round: Option<u8>,
) -> Result<Report> {
    if constructors {
        let (mut r, st) = Report::new(
            "standings.constructors",
            e.constructor_standings(season, round)?,
            e.now(),
        )?;
        let rows = st
            .entries
            .iter()
            .map(|s| {
                vec![
                    s.position_text.clone(),
                    s.team.id.clone(),
                    s.team.name.clone(),
                    points(s.points),
                    s.wins.to_string(),
                ]
            })
            .collect();
        r.sections.push(Section::table(
            Some(format!(
                "{} constructors' championship · after round {}",
                st.season, st.round
            )),
            vec![
                num("position", "Pos"),
                col("team_id", "Id"),
                col("team", "Team"),
                num("points", "Pts"),
                num("wins", "Wins"),
            ],
            rows,
        ));
        r.csv = Some(0);
        return Ok(r);
    }
    let (mut r, st) = Report::new(
        "standings.drivers",
        e.driver_standings(season, round)?,
        e.now(),
    )?;
    let rows = st
        .entries
        .iter()
        .map(|s| {
            vec![
                s.position_text.clone(),
                opt(s.driver.code.clone()),
                driver_name(&s.driver),
                s.driver.id.clone(),
                teams(&s.teams),
                points(s.points),
                s.wins.to_string(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} drivers' championship · after round {}",
            st.season, st.round
        )),
        vec![
            num("position", "Pos"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("teams", "Team"),
            num("points", "Pts"),
            num("wins", "Wins"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn results(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    sprint: bool,
) -> Result<Report> {
    let kind = if sprint {
        RaceKind::Sprint
    } else {
        RaceKind::Race
    };
    let (mut r, res) = Report::new(
        "results",
        e.race_results(season, &event_sel(event), kind)?,
        e.now(),
    )?;
    let rows = res
        .entries
        .iter()
        .map(|x| {
            let fastest = x.fastest_lap.as_ref().filter(|f| f.rank == Some(1));
            vec![
                x.position_text.clone(),
                opt(x.number),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.team.name.clone(),
                match x.grid {
                    Some(0) => "pit".into(),
                    g => opt(g),
                },
                opt(x.laps),
                x.time_text.clone().unwrap_or_else(|| x.status.clone()),
                x.status.clone(),
                opt(x.time_ms),
                points(x.points),
                fastest
                    .and_then(|f| f.time_ms)
                    .map(duration_ms)
                    .unwrap_or_default(),
            ]
        })
        .collect();
    let what = if sprint { "Sprint" } else { "Race" };
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {what}",
            res.event.season, res.event.name, res.event.round
        )),
        vec![
            num("position", "Pos"),
            num("number", "No"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("grid", "Grid"),
            num("laps", "Laps"),
            col("time_text", "Time/Status"),
            csv_only("status"),
            csv_only("time_ms"),
            num("points", "Pts"),
            col("fastest_lap", "Fastest lap"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn qualifying(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    sprint: bool,
) -> Result<Report> {
    let sel = event_sel(event);
    let res = if sprint {
        e.sprint_qualifying(season, &sel)?
    } else {
        e.qualifying(season, &sel)?
    };
    let (mut r, q) = Report::new("qualifying", res, e.now())?;
    let (label, [t1, t2, t3]) = if sprint {
        ("Sprint Qualifying", ["SQ1", "SQ2", "SQ3"])
    } else {
        ("Qualifying", ["Q1", "Q2", "Q3"])
    };
    let t = |ms: Option<u64>| ms.map(duration_ms).unwrap_or_default();
    let rows = q
        .entries
        .iter()
        .map(|x| {
            vec![
                opt(x.position),
                opt(x.number),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.team.name.clone(),
                t(x.q1_ms),
                t(x.q2_ms),
                t(x.q3_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {label}",
            q.event.season, q.event.name, q.event.round
        )),
        vec![
            num("position", "Pos"),
            num("number", "No"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("q1", t1),
            num("q2", t2),
            num("q3", t3),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn driver(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("driver", e.driver(sel, season)?, e.now())?;
    let d = &p.driver;
    r.sections.push(Section::kv(
        Some(driver_name(d)),
        vec![
            ("Id", d.id.clone()),
            ("Code", opt(d.code.clone())),
            ("Number", opt(d.permanent_number)),
            ("Nationality", opt(d.nationality.clone())),
            ("Born", opt(d.date_of_birth)),
            ("Info", opt(d.url.clone())),
        ],
    ));
    r.sections.push(Section::kv(
        Some(format!("{} season", p.season)),
        vec![
            ("Team", teams(&p.teams)),
            ("Position", opt(p.position)),
            ("Points", p.points.map(points).unwrap_or_default()),
            ("Wins", opt(p.wins)),
        ],
    ));
    Ok(r)
}

pub fn team(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("team", e.team(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(p.team.name.clone()),
        vec![
            ("Id", p.team.id.clone()),
            ("Nationality", opt(p.team.nationality.clone())),
            ("Info", opt(p.team.url.clone())),
            ("Season", p.season.to_string()),
            ("Position", opt(p.position)),
            ("Points", p.points.map(points).unwrap_or_default()),
            ("Wins", opt(p.wins)),
        ],
    ));
    let rows = p
        .drivers
        .iter()
        .map(|d| {
            vec![
                opt(d.code.clone()),
                driver_name(d),
                d.id.clone(),
                opt(d.nationality.clone()),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!("{} drivers", p.season)),
        vec![
            col("code", "Code"),
            col("driver", "Driver"),
            col("driver_id", "Id"),
            col("nationality", "Nationality"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn circuit(e: &Engine, sel: &str) -> Result<Report> {
    let (mut r, p) = Report::new("circuit", e.circuit(sel)?, e.now())?;
    let c = &p.circuit;
    r.sections.push(Section::kv(
        Some(c.name.clone()),
        vec![
            ("Id", c.id.clone()),
            ("Location", format!("{}, {}", c.locality, c.country)),
            (
                "Coordinates",
                match (c.lat, c.long) {
                    (Some(a), Some(b)) => format!("{a}, {b}"),
                    _ => String::new(),
                },
            ),
            ("Races held", p.winners.len().to_string()),
            ("Info", opt(c.url.clone())),
        ],
    ));
    let rows = p
        .winners
        .iter()
        .map(|w| {
            vec![
                w.event.season.to_string(),
                w.event.name.clone(),
                driver_name(&w.driver),
                w.driver.id.clone(),
                w.team.name.clone(),
                opt(w.grid),
                w.pole_start.as_ref().map(driver_name).unwrap_or_default(),
                opt(w.pole_start.as_ref().map(|d| d.id.clone())),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some("Winners".into()),
        vec![
            num("season", "Season"),
            col("event", "Grand Prix"),
            col("driver", "Winner"),
            csv_only("driver_id"),
            col("team", "Team"),
            num("grid", "Grid"),
            col("pole_start", "Started P1"),
            csv_only("pole_start_id"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

fn career_sections(r: &mut Report, t: &CareerTotals, seasons: &[SeasonRecord], with_teams: bool) {
    r.sections.push(Section::kv(
        Some("Career".into()),
        vec![
            ("Seasons", t.seasons.to_string()),
            ("Titles", t.titles.to_string()),
            ("Entries", t.entries.to_string()),
            ("Wins", t.wins.to_string()),
            ("Podiums", t.podiums.to_string()),
            ("Pole starts", t.pole_starts.to_string()),
        ],
    ));
    let rows = seasons
        .iter()
        .map(|s| {
            let mut row = vec![
                s.season.to_string(),
                opt(s.position),
                s.points.map(points).unwrap_or_default(),
                opt(s.wins),
            ];
            if with_teams {
                row.push(teams(&s.teams));
            }
            row
        })
        .collect();
    let mut cols = vec![
        num("season", "Season"),
        num("position", "Pos"),
        num("points", "Points"),
        num("wins", "Wins"),
    ];
    if with_teams {
        cols.push(col("teams", "Team"));
    }
    r.sections
        .push(Section::table(Some("By season".into()), cols, rows));
    r.csv = Some(1);
}

pub fn driver_career(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("driver.career", e.driver_career(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(driver_name(&c.driver)),
        vec![
            ("Id", c.driver.id.clone()),
            ("Nationality", opt(c.driver.nationality.clone())),
        ],
    ));
    career_sections(&mut r, &c.totals, &c.seasons, true);
    Ok(r)
}

pub fn team_career(e: &Engine, sel: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("team.career", e.team_career(sel, season)?, e.now())?;
    r.sections.push(Section::kv(
        Some(c.team.name.clone()),
        vec![
            ("Id", c.team.id.clone()),
            ("Nationality", opt(c.team.nationality.clone())),
        ],
    ));
    career_sections(&mut r, &c.totals, &c.seasons, false);
    Ok(r)
}

pub fn compare(e: &Engine, a: &str, b: &str, season: SeasonSel) -> Result<Report> {
    let (mut r, c) = Report::new("compare", e.compare(a, b, season)?, e.now())?;
    let (ca, cb) = (opt(c.a.driver.code.clone()), opt(c.b.driver.code.clone()));
    let pair = |f: fn(&H2hDriver) -> String| format!("{} – {}", f(&c.a), f(&c.b));
    r.sections.push(Section::kv(
        Some(format!(
            "{} season: {} vs {}",
            c.season,
            driver_name(&c.a.driver),
            driver_name(&c.b.driver)
        )),
        vec![
            ("Championship", pair(|d| opt(d.position))),
            ("Points", pair(|d| d.points.map(points).unwrap_or_default())),
            ("Wins", pair(|d| d.wins.to_string())),
            ("Podiums", pair(|d| d.podiums.to_string())),
            ("Finished ahead", pair(|d| d.races_ahead.to_string())),
            ("Qualified ahead", pair(|d| d.qualifying_ahead.to_string())),
        ],
    ));
    let side = |x: &Option<H2hEntry>| match x {
        Some(x) => [opt(x.qualifying), opt(x.grid), x.position_text.clone()],
        None => Default::default(),
    };
    let rows = c
        .races
        .iter()
        .map(|race| {
            let mut row = vec![race.event.round.to_string(), race.event.name.clone()];
            row.extend(side(&race.a));
            row.extend(side(&race.b));
            row
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!("Race by race ({ca} | {cb})")),
        vec![
            num("round", "Rd"),
            col("event", "Grand Prix"),
            num("a_qualifying", "Q"),
            num("a_grid", "Grid"),
            num("a_finish", "Fin"),
            num("b_qualifying", "Q"),
            num("b_grid", "Grid"),
            num("b_finish", "Fin"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn records(e: &Engine, kind: RecordKind, teams: bool, limit: usize) -> Result<Report> {
    let (mut r, rec) = Report::new(
        "records",
        e.records(kind, teams, (limit > 0).then_some(limit))?,
        e.now(),
    )?;
    let what = match kind {
        RecordKind::Wins => "Wins",
        RecordKind::PoleStarts => "Pole starts",
        RecordKind::Podiums => "Podiums",
    };
    let rows = rec
        .entries
        .iter()
        .map(|x| {
            vec![
                x.rank.to_string(),
                x.name.clone(),
                x.id.clone(),
                x.count.to_string(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "All-time {}{}",
            what.to_lowercase(),
            if teams { " by team" } else { "" }
        )),
        vec![
            num("rank", "#"),
            col("name", if teams { "Team" } else { "Driver" }),
            csv_only("id"),
            num("count", what),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn laps(
    e: &Engine,
    driver: &str,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, l) = Report::new(
        "laps",
        e.laps(driver, season, &event_sel(event), session)?,
        e.now(),
    )?;
    let t = |ms: Option<u64>| ms.map(duration_ms).unwrap_or_default();
    let detailed = l
        .laps
        .iter()
        .any(|x| x.sector1_ms.is_some() || x.compound.is_some());
    let rows = l
        .laps
        .iter()
        .map(|x| {
            let mut row = vec![
                x.lap.to_string(),
                opt(x.position),
                t(x.time_ms),
                opt(x.time_ms),
            ];
            if detailed {
                row.extend([
                    t(x.sector1_ms),
                    t(x.sector2_ms),
                    t(x.sector3_ms),
                    opt(x.speed_trap_kph),
                    opt(x.compound.clone()),
                    opt(x.tyre_age),
                    if x.pit_out_lap == Some(true) {
                        "out".into()
                    } else {
                        String::new()
                    },
                ]);
            }
            row
        })
        .collect();
    let mut cols = vec![
        num("lap", "Lap"),
        num("position", "Pos"),
        num("time", "Time"),
        csv_only("time_ms"),
    ];
    if detailed {
        cols.extend([
            num("s1", "S1"),
            num("s2", "S2"),
            num("s3", "S3"),
            num("speed_trap_kph", "Trap"),
            col("compound", "Tyre"),
            num("tyre_age", "Age"),
            col("pit", "Pit"),
        ]);
    }
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · {} · {} laps",
            l.event.season,
            l.event.name,
            l.event.round,
            l.session.label(),
            driver_name(&l.driver)
        )),
        cols,
        rows,
    ));
    // Cap at 107% of the best lap so pit and safety car laps do not flatten the rest.
    if let Some(best) = l.laps.iter().filter_map(|x| x.time_ms).min() {
        let cap = best as f64 * 1.07;
        let pts: Vec<_> = l
            .laps
            .iter()
            .filter_map(|x| Some((x.lap as f64, (x.time_ms? as f64).min(cap))))
            .collect();
        r.sections.push(Section::kv(
            None,
            vec![(
                "Lap times (up = slower, capped at 107%)",
                sparklines(&[pts], SPARK_WIDTH).remove(0),
            )],
        ));
    }
    r.csv = Some(0);
    Ok(r)
}

fn heading(ev: &EventRef, session: SessionKind, what: &str) -> Option<String> {
    Some(format!(
        "{} {} · Round {} · {} · {what}",
        ev.season,
        ev.name,
        ev.round,
        session.label()
    ))
}

pub fn telemetry(
    e: &Engine,
    driver: &str,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
    lap: Option<u32>,
    vs: Option<&str>,
) -> Result<Report> {
    let (mut r, t) = Report::new(
        "telemetry",
        e.telemetry(driver, season, &event_sel(event), session, lap, vs)?,
        e.now(),
    )?;
    let share = |x: &LapTrace, f: fn(&TelemetrySample) -> bool| {
        let n = x.samples.len().max(1) as f64;
        format!(
            "{:.0}%",
            100.0 * x.samples.iter().filter(|s| f(s)).count() as f64 / n
        )
    };
    let speed = |x: &LapTrace, max: bool| {
        let v = x.samples.iter().filter_map(|s| s.speed_kph);
        let m = if max {
            v.reduce(f64::max)
        } else {
            v.reduce(f64::min)
        };
        m.map(|m| format!("{m:.0}")).unwrap_or_default()
    };
    let traces: Vec<&LapTrace> = std::iter::once(&t.lap).chain(t.vs.as_ref()).collect();
    let both = |f: &dyn Fn(&LapTrace) -> String| {
        traces.iter().map(|x| f(x)).collect::<Vec<_>>().join(" – ")
    };
    let mut pairs = vec![
        ("Driver", both(&|x| opt(x.driver.code.clone()))),
        ("Lap", both(&|x| x.lap.to_string())),
        (
            "Lap time",
            both(&|x| x.lap_time_ms.map(duration_ms).unwrap_or_default()),
        ),
        ("Tyre", both(&|x| opt(x.compound.clone()))),
        ("Samples", both(&|x| x.samples.len().to_string())),
        ("Top speed km/h", both(&|x| speed(x, true))),
        ("Min speed km/h", both(&|x| speed(x, false))),
        (
            "Full throttle",
            both(&|x| share(x, |s| s.throttle_pct.is_some_and(|v| v >= 98.0))),
        ),
        ("Braking", both(&|x| share(x, |s| s.brake == Some(true)))),
        (
            "DRS open",
            both(&|x| share(x, |s| s.drs_open == Some(true))),
        ),
    ];
    if let Some(last) = t.lap.samples.iter().rev().find_map(|s| s.delta_ms) {
        pairs.push((
            "Delta at last common point",
            format!("{:+.3}s", last as f64 / 1000.0),
        ));
    }
    r.sections.push(Section::kv(
        Some(format!(
            "{} {} · Round {} · {} · Telemetry",
            t.event.season,
            t.event.name,
            t.event.round,
            t.session.label()
        )),
        pairs,
    ));
    let rows = t
        .lap
        .samples
        .iter()
        .map(|s| {
            vec![
                s.time.to_string(),
                s.elapsed_ms.to_string(),
                format!("{:.1}", s.distance_m),
                opt(s.speed_kph),
                opt(s.rpm),
                opt(s.gear),
                opt(s.throttle_pct),
                opt(s.brake),
                opt(s.drs_open),
                opt(s.delta_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        None,
        [
            "time",
            "elapsed_ms",
            "distance_m",
            "speed_kph",
            "rpm",
            "gear",
            "throttle_pct",
            "brake",
            "drs_open",
            "delta_ms",
        ]
        .into_iter()
        .map(csv_only)
        .collect(),
        rows,
    ));
    let code = |x: &LapTrace| opt(x.driver.code.clone());
    let speed: Vec<Vec<(f64, f64)>> = traces
        .iter()
        .map(|x| {
            x.samples
                .iter()
                .filter_map(|s| Some((s.distance_m, s.speed_kph?)))
                .collect()
        })
        .collect();
    let mut charts: Vec<Vec<String>> = traces
        .iter()
        .zip(sparklines(&speed, SPARK_WIDTH))
        .map(|(x, line)| vec![code(x), "Speed".into(), line])
        .collect();
    if let Some(vs) = &t.vs {
        let pts: Vec<_> = t
            .lap
            .samples
            .iter()
            .filter_map(|s| Some((s.distance_m, s.delta_ms? as f64)))
            .collect();
        charts.push(vec![
            code(&t.lap),
            format!("Delta to {} (up = gaining)", code(vs)),
            sparklines(&[pts], SPARK_WIDTH).remove(0),
        ]);
    }
    r.sections.push(Section::table(
        Some("By distance".into()),
        vec![col("code", "Code"), col("trace", "Trace"), col("chart", "")],
        charts,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn stints(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, s) = Report::new(
        "stints",
        e.stints(season, &event_sel(event), session)?,
        e.now(),
    )?;
    let rows = s
        .entries
        .iter()
        .map(|x| {
            vec![
                x.car_number.to_string(),
                opt(x.driver.as_ref().and_then(|d| d.code.clone())),
                x.driver.as_ref().map(driver_name).unwrap_or_default(),
                x.number.to_string(),
                opt(x.compound.clone()),
                opt(x.lap_start),
                opt(x.lap_end),
                opt(x.tyre_age_at_start),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        heading(&s.event, s.session, "Stints"),
        vec![
            num("number", "No"),
            col("code", "Code"),
            col("driver", "Driver"),
            num("stint", "Stint"),
            col("compound", "Tyre"),
            num("lap_start", "From"),
            num("lap_end", "To"),
            num("tyre_age_at_start", "Age"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn weather(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, w) = Report::new(
        "weather",
        e.weather(season, &event_sel(event), session)?,
        e.now(),
    )?;
    let range = |f: fn(&WeatherSample) -> Option<f64>| {
        let v: Vec<f64> = w.samples.iter().filter_map(f).collect();
        match (
            v.iter().copied().reduce(f64::min),
            v.iter().copied().reduce(f64::max),
        ) {
            (Some(a), Some(b)) => format!("{a:.1} – {b:.1}"),
            _ => String::new(),
        }
    };
    let rain = w
        .samples
        .iter()
        .filter(|s| s.rainfall == Some(true))
        .count();
    r.sections.push(Section::kv(
        heading(&w.event, w.session, "Weather"),
        vec![
            ("Samples", w.samples.len().to_string()),
            ("Air °C", range(|s| s.air_c)),
            ("Track °C", range(|s| s.track_c)),
            ("Humidity %", range(|s| s.humidity_pct)),
            ("Wind m/s", range(|s| s.wind_speed_ms)),
            (
                "Rain",
                if rain == 0 {
                    "none".into()
                } else {
                    format!("in {rain} samples")
                },
            ),
        ],
    ));
    let rows = w
        .samples
        .iter()
        .map(|s| {
            vec![
                s.time.to_string(),
                opt(s.air_c),
                opt(s.track_c),
                opt(s.humidity_pct),
                opt(s.pressure_hpa),
                opt(s.rainfall),
                opt(s.wind_speed_ms),
                opt(s.wind_direction_deg),
            ]
        })
        .collect();
    // Per-minute samples go to CSV and JSON only; the table shows the summary.
    r.sections.push(Section::table(
        None,
        vec![
            csv_only("time"),
            csv_only("air_c"),
            csv_only("track_c"),
            csv_only("humidity_pct"),
            csv_only("pressure_hpa"),
            csv_only("rainfall"),
            csv_only("wind_speed_ms"),
            csv_only("wind_direction_deg"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn race_control(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, rc) = Report::new(
        "race-control",
        e.race_control(season, &event_sel(event), session)?,
        e.now(),
    )?;
    let rows = rc
        .messages
        .iter()
        .map(|m| {
            vec![
                local_time(m.time),
                m.time.to_string(),
                opt(m.lap),
                m.category.clone(),
                opt(m.flag.clone()),
                opt(m.car_number),
                m.message.clone(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        heading(&rc.event, rc.session, "Race control"),
        vec![
            col("local_time", "Time"),
            csv_only("time"),
            num("lap", "Lap"),
            col("category", "Category"),
            col("flag", "Flag"),
            num("car_number", "Car"),
            col("message", "Message"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn pace(
    e: &Engine,
    drivers: &[String],
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, p) = Report::new(
        "pace",
        e.pace(drivers, season, &event_sel(event), session)?,
        e.now(),
    )?;
    let t = |ms: Option<u64>| ms.map(duration_ms).unwrap_or_default();
    let rows = p
        .drivers
        .iter()
        .map(|d| {
            vec![
                opt(d.driver.code.clone()),
                driver_name(&d.driver),
                format!("{}/{}", d.laps_clean, d.laps_total),
                t(d.best_ms),
                t(d.median_ms),
                d.stdev_ms.map(|s| format!("{:.0}", s)).unwrap_or_default(),
            ]
        })
        .collect();
    let mut head = heading(&p.event, p.session, "Clean-lap pace").unwrap_or_default();
    if let Some(dl) = p.median_delta_ms {
        head.push_str(&format!(
            " · median delta {}{:.3}s",
            if dl >= 0 { "+" } else { "-" },
            dl.unsigned_abs() as f64 / 1000.0
        ));
    }
    r.sections.push(Section::table(
        Some(head),
        vec![
            col("code", "Code"),
            col("driver", "Driver"),
            num("clean_laps", "Clean"),
            num("best", "Best"),
            num("median", "Median"),
            num("stdev_ms", "SD ms"),
        ],
        rows,
    ));
    let stint_rows = p
        .drivers
        .iter()
        .flat_map(|d| {
            d.stints.iter().map(|s| {
                vec![
                    opt(d.driver.code.clone()),
                    s.stint.to_string(),
                    opt(s.compound.clone()),
                    s.laps.to_string(),
                    duration_ms(s.median_ms),
                    s.slope_ms_per_lap
                        .map(|v| format!("{v:+.0}"))
                        .unwrap_or_default(),
                    s.slope_stderr_ms
                        .map(|v| format!("±{v:.0}"))
                        .unwrap_or_default(),
                ]
            })
        })
        .collect();
    r.sections.push(Section::table(
        Some("Stints (slope = ms per lap of tyre age, not fuel-corrected)".into()),
        vec![
            col("code", "Code"),
            num("stint", "Stint"),
            col("compound", "Tyre"),
            num("laps", "Laps"),
            num("median", "Median"),
            num("slope_ms_per_lap", "Slope"),
            num("slope_stderr_ms", "±SE"),
        ],
        stint_rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

#[allow(clippy::too_many_arguments)]
pub fn simulate(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
    driver: &str,
    pit_laps: &[u32],
    compounds: Option<&[String]>,
    runs: u32,
    seed: u64,
    safety_cars: SafetyCars,
) -> Result<Report> {
    let data = e.simulate(
        season,
        &event_sel(event),
        session,
        driver,
        pit_laps,
        compounds,
        runs,
        seed,
        safety_cars,
    )?;
    let (mut r, s) = Report::new("simulate", data, e.now())?;
    let signed = |ms: i64| {
        format!(
            "{}{:.1}s",
            if ms < 0 { "-" } else { "+" },
            ms.unsigned_abs() as f64 / 1000.0
        )
    };
    let laps = |v: &[u32]| {
        if v.is_empty() {
            "none".to_owned()
        } else {
            v.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
        }
    };
    let rows = s
        .strategies
        .iter()
        .map(|x| {
            vec![
                x.name.clone(),
                laps(&x.pit_laps),
                x.compounds.join(" → "),
                duration_ms(x.time.p10),
                duration_ms(x.time.p50),
                duration_ms(x.time.p90),
            ]
        })
        .collect();
    let head = heading(
        &s.event,
        s.session,
        &format!("Strategy simulation · {}", driver_name(&s.driver)),
    )
    .unwrap_or_default();
    r.sections.push(Section::table(
        Some(head),
        vec![
            col("strategy", "Strategy"),
            col("pit_laps", "Stops after lap"),
            col("compounds", "Tyres"),
            num("p10", "P10"),
            num("p50", "P50"),
            num("p90", "P90"),
        ],
        rows,
    ));
    let m = &s.model;
    r.sections.push(Section::kv(
        Some(format!(
            "Proposed minus actual ({} runs, seed {})",
            s.runs, s.seed
        )),
        vec![
            ("P50", signed(s.delta.p50)),
            (
                "P10 to P90",
                format!("{} to {}", signed(s.delta.p10), signed(s.delta.p90)),
            ),
            (
                "Proposed faster",
                format!("{:.0}% of runs", s.proposed_faster_share * 100.0),
            ),
            (
                "Actual time",
                s.actual_ms
                    .map(duration_ms)
                    .unwrap_or_else(|| "did not finish".into()),
            ),
            (
                "Pit loss",
                format!(
                    "{:.1}s ±{:.1}s ({} stops)",
                    m.pit_loss_ms / 1000.0,
                    m.pit_loss_sd_ms / 1000.0,
                    m.pit_stops_used
                ),
            ),
            (
                "Fuel",
                format!(
                    "{:+.0} ms per lap ±{:.0}",
                    m.fuel_ms_per_lap, m.fuel_stderr_ms
                ),
            ),
            (
                "Lap scatter",
                format!("{:.0} ms ({} laps fitted)", m.residual_sd_ms, m.laps_used),
            ),
            ("Safety cars", safety_car_text(m)),
        ],
    ));
    let compound_rows = m
        .compounds
        .iter()
        .map(|c| {
            vec![
                c.compound.clone(),
                c.laps.to_string(),
                format!("{:+.0}", c.offset_ms),
                format!("±{:.0}", c.offset_stderr_ms),
                format!("{:+.1}", c.wear_ms_per_lap),
                format!("±{:.1}", c.wear_stderr_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "Model (offsets against {}; wear = ms per lap of tyre age)",
            m.reference_compound
        )),
        vec![
            col("compound", "Tyre"),
            num("laps", "Laps"),
            num("offset_ms", "Offset"),
            num("offset_stderr_ms", "±SE"),
            num("wear_ms_per_lap", "Wear"),
            num("wear_stderr_ms", "±SE"),
        ],
        compound_rows,
    ));
    if !s.notes.is_empty() {
        r.sections
            .push(Section::kv(Some(s.notes.join("\n")), vec![]));
    }
    r.csv = Some(0);
    Ok(r)
}

fn safety_car_text(m: &SimModel) -> String {
    let Some(s) = &m.safety_cars else {
        return "off".into();
    };
    let which = match (s.race_sc_chance, s.race_sc_or_vsc_chance) {
        (Some(sc), Some(any)) => format!(
            "{:.0}% chance of one, {:.0}% with VSCs; strategies pit under one if due within {} laps (VSC {})",
            sc * 100.0,
            any * 100.0,
            s.sc_react_laps.unwrap_or(0),
            s.vsc_react_laps.unwrap_or(0)
        ),
        _ if s.actual.is_empty() => "the race's own: none".into(),
        _ => {
            let laps: Vec<String> = s
                .actual
                .iter()
                .map(|n| match n.from_lap == n.to_lap {
                    true => format!("{} lap {}", n.kind.to_uppercase(), n.from_lap),
                    false => format!("{} laps {}-{}", n.kind.to_uppercase(), n.from_lap, n.to_lap),
                })
                .collect();
            format!("the race's own: {}", laps.join(", "))
        }
    };
    format!(
        "{which}; a stop under one costs {:.0}% (VSC {:.0}%)",
        s.sc_pit_loss_share * 100.0,
        s.vsc_pit_loss_share * 100.0
    )
}

#[allow(clippy::too_many_arguments)]
pub fn optimize_strategy(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
    driver: &str,
    runs: u32,
    seed: u64,
    safety_cars: SafetyCars,
) -> Result<Report> {
    let data = e.optimize_strategy(
        season,
        &event_sel(event),
        session,
        driver,
        runs,
        seed,
        safety_cars,
    )?;
    let (mut r, s) = Report::new("optimize.strategy", data, e.now())?;
    let signed = |ms: i64| {
        format!(
            "{}{:.1}s",
            if ms < 0 { "-" } else { "+" },
            ms.unsigned_abs() as f64 / 1000.0
        )
    };
    let laps = |v: &[u32]| {
        if v.is_empty() {
            "none".to_owned()
        } else {
            v.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
        }
    };
    let mut rows = vec![vec![
        "actual".to_owned(),
        laps(&s.actual.pit_laps),
        s.actual.compounds.join(" → "),
        duration_ms(s.actual.time.p50),
        String::new(),
        String::new(),
        String::new(),
    ]];
    rows.extend(s.candidates.iter().enumerate().map(|(i, c)| {
        vec![
            (i + 1).to_string(),
            laps(&c.pit_laps),
            c.compounds.join(" → "),
            duration_ms(c.time.p50),
            signed(c.delta.p50),
            format!("{} to {}", signed(c.delta.p10), signed(c.delta.p90)),
            format!("{:.0}%", c.faster_share * 100.0),
        ]
    }));
    let head = heading(
        &s.event,
        s.session,
        &format!("Strategy search · {}", driver_name(&s.driver)),
    )
    .unwrap_or_default();
    r.sections.push(Section::table(
        Some(head),
        vec![
            col("rank", "#"),
            col("pit_laps", "Stops after lap"),
            col("compounds", "Tyres"),
            num("p50", "P50"),
            num("delta_p50", "vs actual"),
            col("delta_p10_p90", "P10 to P90"),
            num("faster_share", "Faster"),
        ],
        rows,
    ));
    let m = &s.model;
    r.sections.push(Section::kv(
        Some(format!(
            "{} strategies screened, best {} simulated ({} runs, seed {})",
            s.screened,
            s.candidates.len(),
            s.runs,
            s.seed
        )),
        vec![
            (
                "Pit loss",
                format!(
                    "{:.1}s ±{:.1}s ({} stops)",
                    m.pit_loss_ms / 1000.0,
                    m.pit_loss_sd_ms / 1000.0,
                    m.pit_stops_used
                ),
            ),
            ("Safety cars", safety_car_text(m)),
            (
                "Wear",
                m.compounds
                    .iter()
                    .map(|c| format!("{} {:+.0} ms/lap", c.compound, c.wear_ms_per_lap))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        ],
    ));
    if !s.notes.is_empty() {
        r.sections
            .push(Section::kv(Some(s.notes.join("\n")), vec![]));
    }
    r.csv = Some(0);
    Ok(r)
}

pub fn backtest(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
    fit_share: f64,
    runs: u32,
    seed: u64,
) -> Result<Report> {
    let data = e.backtest(season, &event_sel(event), session, fit_share, runs, seed)?;
    let (mut r, b) = Report::new("backtest", data, e.now())?;
    let signed = |ms: i64| {
        format!(
            "{}{:.1}s",
            if ms < 0 { "-" } else { "+" },
            ms.unsigned_abs() as f64 / 1000.0
        )
    };
    let rows = b
        .drivers
        .iter()
        .map(|d| {
            vec![
                d.driver
                    .as_ref()
                    .and_then(|x| x.code.clone())
                    .unwrap_or_else(|| format!("#{}", d.car_number)),
                d.stops_predicted.to_string(),
                duration_ms(d.actual_ms),
                duration_ms(d.predicted.p10),
                duration_ms(d.predicted.p50),
                duration_ms(d.predicted.p90),
                signed(d.error_ms),
                if d.within_p10_p90 { "yes" } else { "no" }.into(),
            ]
        })
        .collect();
    let head = heading(
        &b.event,
        b.session,
        &format!(
            "Backtest · fitted on laps 1-{}, {} green laps predicted",
            b.fit_laps, b.laps_predicted
        ),
    )
    .unwrap_or_default();
    r.sections.push(Section::table(
        Some(head),
        vec![
            col("code", "Code"),
            num("stops", "Stops"),
            num("actual", "Actual"),
            num("p10", "P10"),
            num("p50", "P50"),
            num("p90", "P90"),
            num("error", "Error"),
            col("within", "In P10-P90"),
        ],
        rows,
    ));
    let s = &b.summary;
    let mut kv = vec![
        ("Drivers", s.drivers.to_string()),
        (
            "Within P10-P90",
            format!(
                "{:.0}% (about 80% if calibrated)",
                s.within_p10_p90_share * 100.0
            ),
        ),
        (
            "Median |error|",
            format!("{:.1}s", s.median_abs_error_ms as f64 / 1000.0),
        ),
        ("Mean error", signed(s.mean_error_ms.round() as i64)),
    ];
    if !b.skipped.is_empty() {
        kv.push(("Skipped", b.skipped.join("; ")));
    }
    r.sections.push(Section::kv(
        Some(format!("Summary ({} runs, seed {})", b.runs, b.seed)),
        kv,
    ));
    r.csv = Some(0);
    Ok(r)
}

pub fn pitstops(e: &Engine, event: &Option<String>, season: SeasonSel) -> Result<Report> {
    let (mut r, p) = Report::new("pitstops", e.pit_stops(season, &event_sel(event))?, e.now())?;
    let rows = p
        .entries
        .iter()
        .map(|x| {
            vec![
                x.lap.to_string(),
                opt(x.driver.code.clone()),
                driver_name(&x.driver),
                x.driver.id.clone(),
                x.stop.to_string(),
                x.duration_ms.map(duration_ms).unwrap_or_default(),
                opt(x.duration_ms),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        Some(format!(
            "{} {} · Round {} · Pit stops",
            p.event.season, p.event.name, p.event.round
        )),
        vec![
            num("lap", "Lap"),
            col("code", "Code"),
            col("driver", "Driver"),
            csv_only("driver_id"),
            num("stop", "Stop"),
            num("duration", "Duration"),
            csv_only("duration_ms"),
        ],
        rows,
    ));
    r.csv = Some(0);
    Ok(r)
}

fn signed_s(ms: Option<i64>) -> String {
    ms.map(|v| format!("{:+.3}", v as f64 / 1000.0))
        .unwrap_or_default()
}

pub fn sectors(
    e: &Engine,
    drivers: &[String],
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, p) = Report::new(
        "sectors",
        e.sectors(drivers, season, &event_sel(event), session)?,
        e.now(),
    )?;
    let t = |ms: Option<u64>| ms.map(duration_ms).unwrap_or_default();
    let s = |x: Option<SectorTime>| t(x.map(|x| x.ms));
    let mut rows: Vec<Vec<String>> = p
        .drivers
        .iter()
        .map(|d| {
            vec![
                opt(d.driver.code.clone()),
                driver_name(&d.driver),
                s(d.sector1),
                s(d.sector2),
                s(d.sector3),
                t(d.ideal_lap_ms),
                t(d.best_lap_ms),
                opt(d.best_lap),
                opt(d.top_speed_trap_kph),
            ]
        })
        .collect();
    if let Some(dl) = &p.delta {
        rows.push(vec![
            "Δ".into(),
            "first − second".into(),
            signed_s(dl.sector1_ms),
            signed_s(dl.sector2_ms),
            signed_s(dl.sector3_ms),
            signed_s(dl.ideal_lap_ms),
            signed_s(dl.best_lap_ms),
            String::new(),
            String::new(),
        ]);
    }
    r.sections.push(Section::table(
        heading(&p.event, p.session, "Best sectors"),
        vec![
            col("code", "Code"),
            col("driver", "Driver"),
            num("sector1", "S1"),
            num("sector2", "S2"),
            num("sector3", "S3"),
            num("ideal_lap", "Ideal"),
            num("best_lap", "Best"),
            num("best_lap_number", "Lap"),
            num("speed_trap_kph", "Trap"),
        ],
        rows,
    ));
    Ok(r)
}

pub fn overtakes(
    e: &Engine,
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
    driver: Option<&str>,
) -> Result<Report> {
    let (mut r, o) = Report::new(
        "overtakes",
        e.overtakes(season, &event_sel(event), session, driver)?,
        e.now(),
    )?;
    let car = |d: &Option<Driver>, n: u32| {
        d.as_ref()
            .and_then(|d| d.code.clone())
            .unwrap_or_else(|| format!("#{n}"))
    };
    let tally = o
        .by_driver
        .iter()
        .map(|t| {
            vec![
                car(&t.driver, t.car_number),
                t.driver.as_ref().map(driver_name).unwrap_or_default(),
                t.made.to_string(),
                t.lost.to_string(),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        heading(
            &o.event,
            o.session,
            "Overtakes (incl. pit stops and penalties)",
        ),
        vec![
            col("code", "Code"),
            col("driver", "Driver"),
            num("made", "Made"),
            num("lost", "Lost"),
        ],
        tally,
    ));
    let rows = o
        .overtakes
        .iter()
        .map(|x| {
            vec![
                local_time(x.time),
                x.time.to_string(),
                x.position.to_string(),
                car(&x.overtaking, x.overtaking_car),
                car(&x.overtaken, x.overtaken_car),
            ]
        })
        .collect();
    r.sections.push(Section::table(
        None,
        vec![
            col("local_time", "Time"),
            csv_only("time"),
            num("position", "For P"),
            col("overtaking", "Overtaking"),
            col("overtaken", "Overtaken"),
        ],
        rows,
    ));
    r.csv = Some(1);
    Ok(r)
}

pub fn gaps(
    e: &Engine,
    drivers: &[String],
    event: &Option<String>,
    season: SeasonSel,
    session: Option<SessionKind>,
) -> Result<Report> {
    let (mut r, g) = Report::new(
        "gaps",
        e.gaps(drivers, season, &event_sel(event), session)?,
        e.now(),
    )?;
    let s = |ms: Option<u64>| {
        ms.map(|v| format!("+{:.3}", v as f64 / 1000.0))
            .unwrap_or_default()
    };
    let mut rows: Vec<(u32, usize, Vec<String>)> = Vec::new();
    for (i, d) in g.drivers.iter().enumerate() {
        for l in &d.laps {
            let leader = match (l.gap_to_leader_ms, l.laps_down) {
                (_, Some(n)) => format!("+{n} lap{}", if n == 1 { "" } else { "s" }),
                (ms, None) => s(ms),
            };
            rows.push((
                l.lap,
                i,
                vec![
                    l.lap.to_string(),
                    opt(d.driver.code.clone()),
                    opt(l.position),
                    leader,
                    opt(l.gap_to_leader_ms),
                    opt(l.laps_down),
                    s(l.interval_ms),
                    opt(l.interval_ms),
                ],
            ));
        }
    }
    // By lap, then in the order the drivers were named.
    rows.sort_by_key(|x| (x.0, x.1));
    r.sections.push(Section::table(
        heading(&g.event, g.session, "Gaps at lap end"),
        vec![
            num("lap", "Lap"),
            col("code", "Code"),
            num("position", "Pos"),
            num("gap_to_leader", "To leader"),
            csv_only("gap_to_leader_ms"),
            csv_only("laps_down"),
            num("interval", "To car ahead"),
            csv_only("interval_ms"),
        ],
        rows.into_iter().map(|x| x.2).collect(),
    ));
    let series: Vec<Vec<(f64, f64)>> = g
        .drivers
        .iter()
        .map(|d| {
            d.laps
                .iter()
                .filter_map(|l| Some((l.lap as f64, l.gap_to_leader_ms? as f64)))
                .collect()
        })
        .collect();
    let charts = g
        .drivers
        .iter()
        .zip(sparklines(&series, SPARK_WIDTH))
        .map(|(d, line)| vec![opt(d.driver.code.clone()), line])
        .collect();
    r.sections.push(Section::table(
        Some("Gap to leader by lap (up = further behind)".into()),
        vec![col("code", "Code"), col("chart", "")],
        charts,
    ));
    r.csv = Some(0);
    Ok(r)
}

/// The tower cells shared by the frame report and the interactive view: position, code,
/// gap, interval, last lap, best lap, tyre, tyre age, pit stops.
pub fn tower_cells(c: &ReplayCar) -> [String; 9] {
    let s = |ms: Option<u64>| {
        ms.map(|v| format!("+{:.3}", v as f64 / 1000.0))
            .unwrap_or_default()
    };
    let gap = match (c.gap_to_leader_ms, c.laps_down) {
        (Some(0), _) => "Leader".into(),
        (_, Some(n)) => format!("+{n} lap{}", if n == 1 { "" } else { "s" }),
        (ms, None) => s(ms),
    };
    [
        opt(c.position),
        c.driver
            .as_ref()
            .and_then(|d| d.code.clone())
            .unwrap_or_else(|| format!("#{}", c.car_number)),
        gap,
        s(c.interval_ms),
        c.last_lap_ms.map(duration_ms).unwrap_or_default(),
        c.best_lap_ms.map(duration_ms).unwrap_or_default(),
        opt(c.compound.clone()),
        opt(c.tyre_age),
        c.pit_stops.to_string(),
    ]
}

/// One replay frame: after lap `lap`, or the finish.
pub fn replay_frame(
    e: &Engine,
    data: f1_cli_engine::Sourced<f1_cli_engine::replay::Replay>,
    lap: Option<u32>,
) -> Result<Report> {
    let r = &data.data;
    let total = r.total_laps();
    let t = match lap {
        Some(0) => r.start(),
        Some(n) if n > total => {
            return Err(f1_cli_engine::Error::NotAvailable(format!(
                "the {} {} had {total} laps",
                r.event.season, r.event.name
            ))
            .into());
        }
        Some(n) => r.time_after_lap(n),
        None => r.end(),
    }
    .ok_or_else(|| f1_cli_engine::Error::NotAvailable("no lap timing in this session".into()))?;
    let frame = r.frame(t, true);
    let (mut rep, f) = Report::new(
        "replay",
        f1_cli_engine::Sourced {
            data: frame,
            sources: data.sources,
            resolved: data.resolved,
        },
        e.now(),
    )?;
    let rows = f
        .cars
        .iter()
        .map(|c| {
            let [pos, code, gap, int, last, best, tyre, age, pits] = tower_cells(c);
            vec![
                pos,
                code,
                gap,
                opt(c.gap_to_leader_ms),
                opt(c.laps_down),
                int,
                opt(c.interval_ms),
                last,
                best,
                tyre,
                age,
                pits,
            ]
        })
        .collect();
    rep.sections.push(Section::table(
        heading(
            &f.event,
            f.session,
            &format!("Lap {}/{} · {}", f.lap, f.total_laps, local_time(f.time)),
        ),
        vec![
            num("position", "Pos"),
            col("code", "Code"),
            num("gap", "Gap"),
            csv_only("gap_to_leader_ms"),
            csv_only("laps_down"),
            num("interval", "Int"),
            csv_only("interval_ms"),
            num("last_lap", "Last"),
            num("best_lap", "Best"),
            col("compound", "Tyre"),
            num("tyre_age", "Age"),
            num("pit_stops", "Pits"),
        ],
        rows,
    ));
    if let Some(w) = &f.weather {
        rep.sections.push(Section::kv(
            Some("Weather".into()),
            vec![
                ("Air °C", opt(w.air_c)),
                ("Track °C", opt(w.track_c)),
                ("Rain", opt(w.rainfall)),
            ],
        ));
    }
    let rc = f
        .race_control
        .iter()
        .map(|m| vec![local_time(m.time), opt(m.lap), m.message.clone()])
        .collect();
    rep.sections.push(Section::table(
        Some("Race control".into()),
        vec![
            col("time", "Time"),
            num("lap", "Lap"),
            col("message", "Message"),
        ],
        rc,
    ));
    rep.csv = Some(0);
    Ok(rep)
}
